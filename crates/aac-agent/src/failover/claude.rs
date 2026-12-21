use super::{Adapter, Context, *};
use crate::claude_usage::{
    desktop,
    http::{self, Client, HttpError},
    normalize,
};
use std::time::Duration;

const SAFE_NAME: &str = r"\A[A-Za-z0-9][A-Za-z0-9_-]{0,63}\z";
const MAX_SOURCES: usize = 64;

pub(crate) struct Claude;
impl Adapter for Claude {
    fn inventory(&mut self, c: &Context) -> Result<Value, ()> {
        let result = proof::scope(|| inventory(c));
        if result == proof::fallback() {
            Err(())
        } else {
            Ok(result)
        }
    }
    async fn collect(&mut self, candidate: &Value, c: &Context) -> Value {
        collect(candidate, c).await
    }
}

fn uuid_lower(v: &Value) -> Option<String> {
    v.as_str()
        .filter(|s| desktop::is_uuid(s))
        .map(str::to_lowercase)
}
fn number_value(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 {
        json!(n as i64)
    } else {
        json!(n)
    }
}

#[allow(clippy::too_many_arguments)]
fn candidate(
    storage: &Path,
    selectors: Vec<String>,
    binding: Value,
    revision: Value,
    email: Value,
    plan: Option<String>,
    private: Value,
) -> Value {
    let mut item = json!({"locator":digest(&json!(["claude", storage.to_string_lossy().replace('\\', "/")])),
        "selectors":selectors,"identity":{"kind":"claude-account-org-v1","key":digest(&json!(["claude", binding]))},
        "revision":digest(&revision),"email":email,"plan":plan});
    if let (Some(obj), Some(extra)) = (item.as_object_mut(), private.as_object()) {
        obj.extend(extra.clone());
    }
    item
}

fn mac_keychain(home: &Path) -> Vec<Value> {
    if !cfg!(target_os = "macos") {
        return vec![];
    }
    let root = home.join(".claude");
    let metadata = claude_metadata(&home.join(".claude.json"));
    let account = &metadata["oauthAccount"];
    let (Some(account_id), Some(org_id), Some(address)) = (
        uuid(&account["accountUuid"]),
        uuid(&account["organizationUuid"]),
        email(&account["emailAddress"], false),
    ) else {
        return vec![];
    };
    let Ok(raw) = crate::claude_usage::keychain::read("Claude Code-credentials", "", false) else {
        return vec![];
    };
    let Some(credentials) = proof::lenient_json(&raw, desktop::MAX_BYTES, false) else {
        return vec![];
    };
    let oauth = &credentials["claudeAiOauth"];
    if !has_profile_scope(oauth) {
        return vec![];
    }
    let Some(token) = secret(&oauth["accessToken"]) else {
        return vec![];
    };
    vec![candidate(
        &root.join("keychain-default"),
        vec!["discover".into(), "claude-profile:default".into()],
        json!([account_id, org_id]),
        json!([oauth, account_id, org_id, address]),
        json!(address),
        desktop_text(&oauth["subscriptionType"], 64),
        json!({"_token":token,"_account":account_id,"_organization":org_id,"_mode":"cli",
            "_expires":oauth["expiresAt"].as_f64().filter(|n| n.is_finite()).map(number_value)}),
    )]
}

#[derive(Default)]
struct Desktop {
    selected_rows: Vec<Value>,
    rows: Vec<Value>,
    sign_in_needed: Vec<String>,
    incomplete: Vec<String>,
}
fn path_key(p: &Path) -> String {
    let text = files::lexical(p).to_string_lossy().replace('/', "\\");
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text
    }
}
fn checked_profile_root(root: &Path, base: Option<&Path>) -> Result<Option<PathBuf>, ()> {
    let text = root.to_string_lossy();
    if !root.is_absolute() || text.starts_with("\\\\") || text.starts_with("//") {
        return Err(());
    }
    let canonical = desktop::canonical_profile_directory_below(root, base).map_err(|_| ())?;
    if canonical == root {
        match std::fs::symlink_metadata(root) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(()),
        }
    }
    Ok(Some(canonical))
}

fn profile_markers_present(root: &Path) -> Result<bool, crate::claude_usage::Unavailable> {
    let config = desktop::regular_file_present(&root.join("config.json"))?;
    let state = desktop::regular_file_present(&root.join("Local State"))?;
    Ok(config && state)
}

fn desktop_selectors(id: &str) -> [String; 2] {
    [
        format!("claude-profile:{id}"),
        format!("claude-desktop-profile:{id}"),
    ]
}

fn named_default(root: &Path) -> bool {
    root.file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("Claude"))
}
type DesktopDecrypt =
    fn(&Path) -> Result<(String, serde_json::Map<String, Value>), crate::claude_usage::Unavailable>;

fn claude_store_dirs(store: &Path) -> Vec<PathBuf> {
    let iter = match aac_files::read::entries(store, 8192) {
        Ok(iter) => iter,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(_) => {
            proof::reject();
            return Vec::new();
        }
    };
    let mut result = Vec::new();
    for entry in iter {
        let Ok(entry) = entry else {
            proof::reject();
            return Vec::new();
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_claude = name == "Claude"
            || name
                .strip_prefix("Claude-")
                .is_some_and(|id| matches(SAFE_NAME, id));
        if !is_claude {
            continue;
        }
        let path = entry.path();
        if std::fs::metadata(&path)
            .map(|m| m.is_dir())
            .unwrap_or(false)
        {
            result.push(path);
        }
    }
    result.sort();
    result
}

fn desktop_candidates_with(
    home: &Path,
    ccs: &Path,
    claude_profile: Option<&Value>,
    decrypt: DesktopDecrypt,
    mac: bool,
) -> Desktop {
    let mut out = Desktop::default();
    let launcher_key = if mac { "mac" } else { "windows" };
    let families = ["claude-profile:*", "claude-desktop-profile:*"];
    let manifest = match proof::scope_opt(|| {
        read(&ccs.join("claude-desktop-profiles.json"), CORE_CAP, true)
    }) {
        Some(value) => value.unwrap_or(Value::Null),
        None => {
            out.incomplete.extend(families.map(String::from));
            Value::Null
        }
    };
    let mut profiles: Vec<Value> = if manifest["version"] == 1 {
        manifest["profiles"].as_array().cloned().unwrap_or_default()
    } else {
        vec![]
    };
    if let Some(selected) = claude_profile {
        let mut launcher =
            json!({"isDefault": selected.get("isDefault").cloned().unwrap_or(json!(false))});
        if let Some(path) = selected.get("profilePath") {
            launcher["profilePath"] = path.clone();
        }
        let mut entry = json!({"id":selected["id"],"email":selected["email"]});
        entry[launcher_key] = launcher;
        profiles.retain(|p| p.get("id") != Some(&selected["id"]));
        profiles.insert(0, entry);
    }
    let mut roots: Vec<(PathBuf, Vec<String>, Option<String>, String)> = vec![];
    let put = |roots: &mut Vec<(PathBuf, Vec<String>, Option<String>, String)>,
               entry: (PathBuf, Vec<String>, Option<String>, String)| {
        let key = path_key(&entry.0);
        if let Some(index) = roots.iter().position(|r| path_key(&r.0) == key) {
            roots[index] = entry;
            index
        } else {
            let index = roots.len();
            roots.push(entry);
            index
        }
    };
    let defaults: Vec<String> = [
        "discover",
        "claude-profile:default",
        "claude-desktop-profile:default",
    ]
    .map(String::from)
    .to_vec();
    let store = if mac {
        home.join("Library/Application Support")
    } else {
        home.join("AppData/Roaming")
    };
    let mut default_roots = vec![if mac {
        desktop::mac_profile_path("default", home, true)
    } else {
        desktop::windows_profile_path("default", home, true)
    }];
    if !mac {
        default_roots.push(home.join("AppData/Roaming/Claude"));
    }
    for root in default_roots {
        put(&mut roots, (root, defaults.clone(), None, "default".into()));
    }
    let store_blocked = {
        let mut path = home.to_path_buf();
        let mut blocked = false;
        if let Ok(rel) = store.strip_prefix(home) {
            for component in rel.components() {
                path.push(component.as_os_str());
                if std::fs::symlink_metadata(&path)
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false)
                {
                    blocked = true;
                    break;
                }
            }
        }
        blocked
    };
    let roaming = if store_blocked {
        out.incomplete.extend(families.map(String::from));
        vec![]
    } else {
        match proof::scope_opt(|| claude_store_dirs(&store)) {
            Some(dirs) => dirs,
            None => {
                out.incomplete.extend(families.map(String::from));
                vec![]
            }
        }
    };
    for root in roaming {
        if std::fs::symlink_metadata(&root)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            out.incomplete.extend(families.map(String::from));
            continue;
        }
        let name = root
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        if let Some(id) = name
            .strip_prefix("Claude-")
            .filter(|id| matches(SAFE_NAME, id))
        {
            let id = id.to_owned();
            put(
                &mut roots,
                (root, desktop_selectors(&id).to_vec(), None, id),
            );
        }
    }
    let mut configured: Vec<String> = vec![];
    let mut assigned: Vec<String> = vec![];
    let mut has_selected_root = false;
    if profiles.len() > MAX_SOURCES {
        out.incomplete.extend(families.map(String::from));
    }
    for (profile_index, profile) in profiles.iter().take(MAX_SOURCES).enumerate() {
        let (Some(id), Some(launcher)) = (
            profile["id"].as_str().filter(|id| matches(SAFE_NAME, id)),
            profile[launcher_key].as_object().filter(|o| !o.is_empty()),
        ) else {
            continue;
        };
        let address = match proof::scope_opt(|| email(&profile["email"], false)) {
            Some(Some(address)) => address,
            Some(None) => continue,
            None => {
                out.incomplete.extend(desktop_selectors(id));
                continue;
            }
        };
        let is_default = launcher.get("isDefault") == Some(&json!(true));
        let supplied = launcher.get("profilePath");
        let mut root = match supplied {
            None if mac => desktop::mac_profile_path(id, home, is_default),
            None => desktop::windows_profile_path(id, home, is_default),
            Some(Value::String(s)) if s.chars().count() <= 4096 && Path::new(s).is_absolute() => {
                if mac {
                    PathBuf::from(s)
                } else {
                    desktop::resolve_windows_profile_root(Path::new(s), home)
                }
            }
            Some(_) => continue,
        };
        root = files::lexical(&root);
        if supplied.is_some() {
            let mut bound = desktop_selectors(id).to_vec();
            if is_default || named_default(&root) {
                bound.extend(desktop_selectors("default"));
            }
            match checked_profile_root(&root, None) {
                Err(()) => out.incomplete.extend(bound.clone()),
                Ok(Some(canonical)) => {
                    let moved = if mac {
                        canonical.clone()
                    } else {
                        desktop::resolve_windows_profile_root(&canonical, home)
                    };
                    root = if moved != canonical {
                        match checked_profile_root(&moved, None) {
                            Ok(Some(current)) => current,
                            Err(()) => {
                                out.incomplete.extend(bound.clone());
                                moved
                            }
                            Ok(None) => moved,
                        }
                    } else {
                        moved
                    };
                }
                Ok(None) => {}
            }
        }
        let key = path_key(&root);
        if assigned.contains(&key) {
            continue;
        }
        assigned.push(key.clone());
        if supplied.is_some() {
            configured.push(key.clone());
        }
        let native = roots
            .iter()
            .find(|r| path_key(&r.0) == key)
            .map(|r| r.1.clone());
        let mut selectors = native.unwrap_or_default();
        selectors.extend(desktop_selectors(id));
        if is_default || named_default(&root) {
            selectors.extend(desktop_selectors("default"));
        }
        selectors.sort();
        selectors.dedup();
        let index = put(&mut roots, (root, selectors, Some(address), id.to_owned()));
        if profile_index == 0 && claude_profile.is_some() {
            roots[..=index].rotate_right(1);
            has_selected_root = true;
        }
    }
    if roots.len() > MAX_SOURCES {
        for (_, selectors, _, _) in roots.drain(MAX_SOURCES..) {
            out.incomplete.extend(selectors);
        }
    }
    for (index, (root, selectors, address, id)) in roots.iter().enumerate() {
        desktop_root(
            home,
            root,
            selectors,
            address.as_deref(),
            id,
            &configured,
            decrypt,
            &mut out,
        );
        if index == 0 && has_selected_root {
            out.selected_rows = std::mem::take(&mut out.rows);
        }
    }
    for (root, selectors, _, _) in &roots {
        if path_key(&desktop::resolve_windows_profile_root(root, home)) != path_key(root) {
            let key = path_key(root);
            for rows in [&mut out.selected_rows, &mut out.rows] {
                rows.retain(|r| {
                    r["_profile_root"]
                        .as_str()
                        .is_none_or(|p| path_key(Path::new(p)) != key)
                });
            }
            out.sign_in_needed.retain(|s| !selectors.contains(s));
        }
    }
    out
}
#[derive(PartialEq, Eq, Debug)]
enum DesktopCacheState {
    Live,
    Expired,
    Absent,
}
fn desktop_cache_state(account: &str, cache: &serde_json::Map<String, Value>) -> DesktopCacheState {
    let now = crate::claude_usage::now_ms() as f64;
    if !desktop::eligible_entries(account, cache, false, None, now).is_empty() {
        DesktopCacheState::Live
    } else if desktop::eligible_entries(account, cache, true, None, 0.0).is_empty() {
        DesktopCacheState::Absent
    } else {
        DesktopCacheState::Expired
    }
}
#[allow(clippy::too_many_arguments)]
fn desktop_root(
    home: &Path,
    root: &Path,
    selectors: &[String],
    address: Option<&str>,
    id: &str,
    configured: &[String],
    decrypt: DesktopDecrypt,
    out: &mut Desktop,
) {
    if path_key(&desktop::resolve_windows_profile_root(root, home)) != path_key(root) {
        return;
    }
    let is_configured = configured.contains(&path_key(root));
    let root = match checked_profile_root(root, (!is_configured).then_some(home)) {
        Ok(Some(canonical)) if is_configured => canonical,
        Ok(Some(_)) => root.to_path_buf(),
        Ok(None) => return,
        Err(()) => {
            out.incomplete.extend(selectors.iter().cloned());
            return;
        }
    };
    match profile_markers_present(&root) {
        Ok(true) => {}
        Ok(false) => return,
        Err(_) => {
            out.incomplete.extend(selectors.iter().cloned());
            return;
        }
    }
    let needed = |out: &mut Desktop| {
        out.sign_in_needed
            .extend(selectors.iter().filter(|s| *s != "discover").cloned())
    };
    match decrypt(&root) {
        Ok((account, cache)) => {
            let entries = desktop::eligible_entries(&account, &cache, true, None, 0.0);
            if path_key(&desktop::resolve_windows_profile_root(&root, home)) != path_key(&root) {
                return;
            }
            match desktop_cache_state(&account, &cache) {
                DesktopCacheState::Expired => needed(out),
                DesktopCacheState::Absent => out.incomplete.extend(selectors.iter().cloned()),
                DesktopCacheState::Live => {}
            }
            for entry in entries {
                let (Some(account_id), Some(org_id)) = (
                    uuid_lower(&json!(account)),
                    uuid_lower(&json!(entry.identities[2])),
                ) else {
                    continue;
                };
                let identities = json!(entry.identities);
                let expires = number_value(entry.expires);
                out.rows.push(candidate(
                    &root.join(format!("oauth-{}", digest(&identities))),
                    selectors.to_vec(),
                    json!([account_id, org_id]),
                    json!([entry.token, identities, address, expires]),
                    json!(address),
                    None,
                    json!({"_token":entry.token,"_account":account_id,"_organization":org_id,"_profile":id,
                        "_mode":"desktop","_expires":expires,"_profile_root":root.to_string_lossy()}),
                ));
            }
        }
        Err(e) if e.status == "needs_sign_in" => needed(out),
        Err(_) => out.incomplete.extend(selectors.iter().cloned()),
    }
}

fn inventory(c: &Context) -> Value {
    inventory_with(
        c,
        c.platform == "windows" || c.platform == "mac",
        desktop::decrypt_cache,
    )
}

fn inventory_with(c: &Context, include_desktop: bool, decrypt: DesktopDecrypt) -> Value {
    if !proof::ascii(&c.home.to_string_lossy()) || !proof::ascii(&c.ccs.to_string_lossy()) {
        return proof::fallback();
    }
    let desktop = if include_desktop {
        desktop_candidates_with(
            &c.home,
            &c.ccs,
            c.claude_profile.as_ref(),
            decrypt,
            c.platform == "mac",
        )
    } else {
        Desktop::default()
    };
    let windows = c.platform == "windows";
    let code = claude_code_candidates(&c.home, &c.ccs, windows);
    let mut rows = desktop.selected_rows;
    rows.extend(code.rows);
    let mut incomplete = desktop.incomplete;
    if code.instance_listing_unread && !incomplete.iter().any(|s| s == "claude-profile:*") {
        incomplete.push("claude-profile:*".into());
        if windows {
            incomplete.push("claude-code-instances:*".into());
        }
    }
    incomplete.extend(code.incomplete);
    match proof::scope_opt(|| mac_keychain(&c.home)) {
        Some(found) => rows.extend(found),
        None => incomplete.extend(["discover".to_owned(), "claude-profile:default".to_owned()]),
    }
    rows.extend(desktop.rows);
    let mut unique: Vec<Value> = vec![];
    let mut dropped_selectors: Vec<String> = vec![];
    for row in rows {
        if let Some(old) = unique.iter_mut().find(|v| v["locator"] == row["locator"]) {
            let mut selectors: Vec<String> = old["selectors"]
                .as_array()
                .into_iter()
                .flatten()
                .chain(row["selectors"].as_array().into_iter().flatten())
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            selectors.sort();
            selectors.dedup();
            old["selectors"] = json!(selectors);
        } else if unique.len() < MAX_SOURCES {
            unique.push(row);
        } else if let Some(selectors) = row["selectors"].as_array() {
            dropped_selectors.extend(
                selectors
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned),
            );
        }
    }
    if !dropped_selectors.is_empty() {
        let kept: std::collections::HashSet<&str> = unique
            .iter()
            .filter_map(|row| row["selectors"].as_array())
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        incomplete.extend(
            dropped_selectors
                .into_iter()
                .filter(|selector| !kept.contains(selector.as_str())),
        );
    }
    let mut needed = desktop.sign_in_needed;
    needed.sort();
    needed.dedup();
    incomplete.sort();
    incomplete.dedup();
    let mut out = json!({"candidates":unique});
    if !needed.is_empty() {
        out["signInNeededSelectors"] = json!(needed);
    }
    if !incomplete.is_empty() {
        out["incompleteSelectors"] = json!(incomplete);
    }
    out
}

fn failure_code(e: HttpError) -> (&'static str, Option<i64>) {
    match e.status {
        _ if e.invalid => ("invalid_response", None),
        Some(429) => ("rate_limited", e.retry_after),
        Some(401) => ("needs_sign_in", None),
        _ => ("unavailable", None),
    }
}
struct Failure(&'static str, Option<i64>);

async fn collect(candidate: &Value, c: &Context) -> Value {
    let mut observed: Vec<Value> = vec![];
    let result = collect_inner(candidate, c, &mut observed).await;
    let mut out = match result {
        Ok(Collected { sample, hold: None }) => json!({"sample":sample,"failureCode":null}),
        Ok(Collected {
            sample,
            hold: Some(retry),
        }) => {
            let mut v = json!({"sample":sample,"failureCode":"rate_limited"});
            if let Some(r) = retry {
                v["retryAfterSeconds"] = json!(r);
            }
            v
        }
        Err(Failure(code, retry)) => {
            let mut v = json!({"sample":null,"failureCode":code});
            if let Some(r) = retry {
                v["retryAfterSeconds"] = json!(r);
            }
            v
        }
    };
    if !observed.is_empty() {
        out["claudeHttp"] = json!(observed);
    }
    out
}
async fn get(
    client: &Client,
    route: &str,
    stage: &str,
    token: &str,
    observed: &mut Vec<Value>,
) -> Result<Value, Failure> {
    let result = client.get(route, token).await;
    let (status, retry) = match &result {
        Ok(_) => (Some(200), None),
        Err(e) => (e.status, e.retry_after),
    };
    if observed.len() < 5 {
        observed.push(json!({"stage":stage,"status":status,"retryAfterSeconds":retry}));
    }
    result.map_err(|e| {
        let (code, retry) = failure_code(e);
        Failure(code, retry)
    })
}
async fn usage(
    client: &Client,
    token: &str,
    user_agent: &str,
    observed: &mut Vec<Value>,
) -> Result<Value, Failure> {
    let result = client.usage(token, user_agent).await;
    let (status, retry) = match &result {
        Ok(_) => (Some(200), None),
        Err(e) => (e.status, e.retry_after),
    };
    if observed.len() < 5 {
        observed.push(json!({"stage":"oauth_usage","status":status,"retryAfterSeconds":retry}));
    }
    result.map_err(|e| {
        let (code, retry) = failure_code(e);
        Failure(code, retry)
    })
}
const OWN_REFRESH_SKEW_MS: f64 = 600_000.0;

fn own_credentials_store(account_dir: &Path) -> Result<aac_files::OwnedStore, Failure> {
    let mut registry = aac_files::Registry::default();
    registry
        .register(aac_files::StoreSpec {
            path: PathBuf::from(".credentials.json"),
            class: aac_files::Class::Cache,
            mode: 0o600,
            max_size: desktop::MAX_BYTES,
            owner: "aac-agent-claude-own".into(),
            schema: "claude-own-credentials-v1".into(),
            backup: aac_files::BackupClass::Sensitive,
        })
        .map_err(|_| Failure("unavailable", None))?;
    registry
        .claim(
            account_dir,
            Path::new(".credentials.json"),
            "aac-agent-claude-own",
        )
        .map_err(|_| Failure("unavailable", None))
}

async fn refresh_own(
    candidate: &Value,
    client: &Client,
    now: f64,
) -> Result<(String, Option<f64>), Failure> {
    let storage = PathBuf::from(candidate["_own_storage"].as_str().unwrap_or(""));
    let Some(account_dir) = storage.parent() else {
        return Err(Failure("needs_sign_in", None));
    };
    let folder_ok = account_dir
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(aac_core::signin::own_folder_name_ok);
    if !account_dir.is_absolute()
        || !folder_ok
        || storage.file_name().and_then(|n| n.to_str()) != Some(".credentials.json")
        || account_dir
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            != Some(aac_core::signin::OWN_LOGINS_DIR)
    {
        return Err(Failure("needs_sign_in", None));
    }
    let store = own_credentials_store(account_dir)?;
    let raw = store.read().map_err(|_| Failure("needs_sign_in", None))?;
    let mut credentials: Value =
        serde_json::from_slice(&raw).map_err(|_| Failure("needs_sign_in", None))?;
    let oauth = credentials["claudeAiOauth"].clone();
    let stored_refresh = oauth["refreshToken"].as_str().unwrap_or("").to_owned();
    let stored_access = oauth["accessToken"].as_str().unwrap_or("").to_owned();
    let stored_expires = oauth["expiresAt"].as_f64();
    if stored_expires.is_some_and(|e| e > now + OWN_REFRESH_SKEW_MS) && !stored_access.is_empty() {
        return Ok((stored_access, stored_expires));
    }
    if stored_refresh.is_empty()
        || !crate::signin::own_login_valid(account_dir, candidate["email"].as_str().unwrap_or(""))
    {
        return Err(Failure("needs_sign_in", None));
    }
    let rotated = client
        .refresh_token(&stored_refresh, http::CLAUDE_CODE_CLIENT_ID)
        .await
        .map_err(|error| {
            if error.invalid_grant || error.status == Some(401) {
                crate::signin::write_own_refresh_needs_sign_in(account_dir, now as i64);
                Failure("needs_sign_in", None)
            } else if error.status == Some(429) {
                Failure("rate_limited", error.retry_after)
            } else {
                Failure("unavailable", None)
            }
        })?;
    let access = rotated["access_token"].as_str().unwrap_or("").to_owned();
    let Some(expires_in) = rotated["expires_in"].as_f64().filter(|v| *v > 0.0) else {
        return Err(Failure("unavailable", None));
    };
    if access.is_empty() {
        return Err(Failure("unavailable", None));
    }
    let refresh = rotated["refresh_token"]
        .as_str()
        .filter(|v| !v.is_empty())
        .unwrap_or(&stored_refresh)
        .to_owned();
    let new_expires = now + expires_in * 1000.0;
    let Some(obj) = credentials["claudeAiOauth"].as_object_mut() else {
        return Err(Failure("needs_sign_in", None));
    };
    obj.insert("accessToken".into(), json!(access));
    obj.insert("refreshToken".into(), json!(refresh));
    obj.insert("expiresAt".into(), json!(number_value(new_expires)));
    if let Some(scope) = rotated["scope"].as_str() {
        let scopes: Vec<Value> = scope
            .split_whitespace()
            .map(|part| json!(part))
            .collect::<Vec<_>>();
        if !scopes.is_empty() {
            obj.insert("scopes".into(), Value::Array(scopes));
        }
    }
    let bytes = serde_json::to_vec(&credentials).map_err(|_| Failure("unavailable", None))?;
    store
        .write_private_cache(&bytes)
        .map_err(|_| Failure("unavailable", None))?;
    crate::signin::clear_own_refresh_state(account_dir);
    Ok((access, Some(new_expires)))
}

async fn collect_inner(
    candidate: &Value,
    c: &Context,
    observed: &mut Vec<Value>,
) -> Result<Collected, Failure> {
    if c.provider != "claude" {
        return Err(Failure("unavailable", None));
    }
    let home = &c.home;
    let root = candidate["_profile_root"].as_str().map(PathBuf::from);
    let verify_root = || match &root {
        Some(r) if path_key(&desktop::resolve_windows_profile_root(r, home)) != path_key(r) => {
            Err(Failure("source_changed", None))
        }
        _ => Ok(()),
    };
    let now = crate::claude_usage::now_ms() as f64;
    let client = Client::new(Duration::from_secs(12), Duration::from_secs(5))
        .ok_or(Failure("unavailable", None))?;
    let (token_owned, expires) = if candidate["_mode"] == "aac-own" {
        refresh_own(candidate, &client, now).await?
    } else {
        (
            candidate["_token"].as_str().unwrap_or("").to_owned(),
            candidate["_expires"].as_f64(),
        )
    };
    if expires.is_some_and(|e| e <= now + 30000.0) {
        return Err(Failure("needs_sign_in", None));
    }
    verify_root()?;
    let token = token_owned.as_str();
    let profile = get(&client, http::PROFILE, "oauth_profile", token, observed).await?;
    let (account, org) = (&profile["account"], &profile["organization"]);
    let account = if account.is_object() {
        account.clone()
    } else {
        json!({})
    };
    let org = if org.is_object() {
        org.clone()
    } else {
        json!({})
    };
    let live_email = email(&account["email"], false);
    if live_email.is_none()
        || (!candidate["email"].is_null() && live_email.as_deref() != candidate["email"].as_str())
        || uuid_lower(&account["uuid"]).as_deref() != candidate["_account"].as_str()
        || uuid_lower(&org["uuid"]).as_deref() != candidate["_organization"].as_str()
    {
        return Err(Failure("identity_mismatch", None));
    }
    verify_root()?;
    let version_dirs = http::cli_version_dirs(home, root.as_deref());
    let user_agent = http::cli_user_agent(&version_dirs);
    let usage = usage(&client, token, &user_agent, observed).await?;
    verify_root()?;
    let mut windows = normalize::normalize_windows(&usage);
    windows.extend(normalize::normalize_reset_credits(
        &usage["cedar_ember"],
        now / 1000.0,
    ));
    windows.extend(normalize::normalize_session_reset_allowance(
        &usage["juniper_tide"],
    ));
    if windows.is_empty() {
        return Err(Failure("invalid_response", None));
    }
    let plan = normalize::claude_plan(&account, &org, &candidate["plan"]);
    let plan_class = normalize::claude_plan_class(&account, &org, plan.as_deref());
    let reset = if normalize::has_reset_grants(&windows) {
        "ok"
    } else {
        "unavailable"
    };
    let organization = candidate["_organization"].as_str().unwrap_or("");
    let (prepaid, hold) = prepaid_windows(&client, organization, token, observed).await;
    let prepaid_status = if prepaid.is_some() {
        "ok"
    } else {
        "unavailable"
    };
    for window in prepaid.unwrap_or_default() {
        if !windows.iter().any(|w| w["key"] == window["key"]) {
            windows.push(window);
        }
    }
    verify_root()?;
    let stamp = normalize::iso_ms(crate::claude_usage::now_ms());
    let platform_label = match c.platform {
        "ubuntu" => "Ubuntu",
        "mac" => "Mac",
        _ => "Windows",
    };
    let mut sample = json!({"id":format!("native:claude:{}", c.platform),"provider":"claude",
        "providerLabel":"Claude","label":"Claude","email":live_email,"plan":plan,"platform":c.platform,
        "source":format!("Claude verified quota on {platform_label}"),"status":"ok","message":null,
        "fetchedAt":stamp,"sampledAt":stamp,"isActive":false,"windows":windows,
        "capabilities":{"codexProfile":null,"claudeProfileId":null,"claudePlatforms":[]}});
    if let Some(class) = plan_class {
        sample["planClass"] = json!(class);
    }
    sample["optionalExtras"] = json!({"resetCredits":reset,"prepaidBalance":prepaid_status});
    if let Some(reason) = normalize::reset_ineligible_reason(&usage["cedar_ember"]) {
        sample["resetIneligibleReason"] = json!(reason);
    }
    sample["optionalExtrasContext"] = json!(aac_core::sha256_hex(
        json!([
            "claude-optional-oauth-v1",
            candidate["identity"],
            candidate["revision"]
        ])
        .to_string()
        .as_bytes()
    ));
    Ok(Collected { sample, hold })
}
async fn prepaid_windows(
    client: &Client,
    organization: &str,
    token: &str,
    observed: &mut Vec<Value>,
) -> (Option<Vec<Value>>, Option<Option<i64>>) {
    let result = client.prepaid(organization, token).await;
    let (status, retry) = match &result {
        Ok(_) => (Some(200), None),
        Err(e) => (e.status, e.retry_after),
    };
    if observed.len() < 5 {
        observed.push(json!({"stage":"optional_web","status":status,"retryAfterSeconds":retry}));
    }
    match result {
        Ok(value) => (Some(normalize::normalize_prepaid(&value)), None),
        Err(e) if e.status == Some(429) => (None, Some(e.retry_after)),
        Err(_) => (None, None),
    }
}
struct Collected {
    sample: Value,
    hold: Option<Option<i64>>,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn write(path: &Path, value: Value) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, serde_json::to_vec(&value).unwrap()).unwrap();
    }
    fn fixture() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        write(
            &home.join(".claude.json"),
            json!({"oauthAccount":{"accountUuid":"11111111-1111-1111-1111-111111111111",
                "organizationUuid":"33333333-3333-3333-3333-333333333333","emailAddress":"user@example.test"}}),
        );
        write(
            &home.join(".claude/.credentials.json"),
            json!({"claudeAiOauth":{"accessToken":"synthetic-token","expiresAt":1,"subscriptionType":"max"}}),
        );
        dir
    }

    #[test]
    fn claude_inventory_is_native_and_never_publishes_the_token() {
        let dir = fixture();
        let home = dir.path().to_string_lossy().to_string();
        let out =
            run(&json!({"version":1,"action":"inventory","provider":"claude","homeDir":home}))
                .expect("inventory");
        assert_ne!(out, proof::fallback());
        let candidates = out["candidates"].as_array().expect("candidates");
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0]["email"], "user@example.test");
        assert!(!out.to_string().contains("synthetic-token"));
    }

    #[cfg(windows)]
    #[test]
    fn unread_instances_listing_does_not_mask_the_default_claude_code_swap() {
        let dir = fixture();
        let home = dir.path();
        let instances = home.join(".ccs/instances");
        write_code_instance(
            &instances.join("work"),
            "22222222-2222-2222-2222-222222222222",
            "44444444-4444-4444-4444-444444444444",
            "work@example.test",
            "synthetic-work-token",
        );
        let request = json!({
            "version": 1, "action": "inventory", "provider": "claude",
            "homeDir": home.to_string_lossy(),
        });
        let before = run(&request).expect("baseline inventory");
        let find_candidate = |address: &str| {
            before["candidates"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["email"] == address)
                .cloned()
                .expect("baseline candidate")
        };
        std::fs::rename(&instances, home.join("instances-backup")).unwrap();
        std::fs::write(&instances, b"not a directory").unwrap();
        write(
            &home.join(".claude.json"),
            json!({"oauthAccount":{
                "accountUuid":"55555555-5555-5555-5555-555555555555",
                "organizationUuid":"33333333-3333-3333-3333-333333333333",
                "emailAddress":"new@example.test"
            }}),
        );
        let after = run(&request).expect("partial inventory");
        assert_eq!(after["candidates"][0]["email"], "new@example.test");
        assert!(
            after["incompleteSelectors"]
                .as_array()
                .is_some_and(|gaps| gaps.contains(&json!("claude-profile:*")))
        );

        let collect = |address| {
            let mut request = request.clone();
            request["action"] = json!("collect");
            request["candidate"] = find_candidate(address);
            run(&request).expect("collect")
        };
        assert_eq!(collect("work@example.test")["failureCode"], "unavailable");
        assert_eq!(
            collect("user@example.test")["failureCode"],
            "source_changed"
        );
        std::fs::write(home.join(".claude.json"), b"invalid JSON").unwrap();
        assert_eq!(collect("user@example.test")["failureCode"], "unavailable");
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn non_windows_claude_inventory_keeps_the_release_69_instances_wildcard() {
        let dir = fixture();
        let ccs = dir.path().join(".ccs");
        std::fs::create_dir(&ccs).unwrap();
        std::fs::write(ccs.join("instances"), b"not a directory").unwrap();
        for platform in ["ubuntu", "mac"] {
            let context = Context {
                provider: "claude".into(),
                platform,
                home: dir.path().to_owned(),
                ccs: ccs.clone(),
                claude_profile: None,
            };
            let out = proof::scope(|| inventory(&context));
            assert_eq!(out["candidates"][0]["email"], "user@example.test");
            assert_eq!(out["incompleteSelectors"], json!(["claude-profile:*"]));
        }
    }

    #[test]
    fn desktop_cache_state_separates_expired_from_another_accounts_login() {
        let a = "11111111-1111-1111-1111-111111111111";
        let b = "22222222-2222-2222-2222-222222222222";
        let c = "55555555-5555-5555-5555-555555555555";
        let o = "33333333-3333-3333-3333-333333333333";
        let key = |account: &str| {
            format!("acct:{account}|{c}:{o}:https://api.anthropic.com:user:profile")
        };
        let cache = |account: &str, expires: i64| {
            json!({key(account): {"token":"synthetic-token","expiresAt":expires}})
                .as_object()
                .unwrap()
                .clone()
        };
        let live = 9_000_000_000_000_i64;
        assert_eq!(
            desktop_cache_state(a, &cache(a, live)),
            DesktopCacheState::Live
        );
        assert_eq!(
            desktop_cache_state(a, &cache(a, 1)),
            DesktopCacheState::Expired
        );
        assert_eq!(
            desktop_cache_state(a, &cache(b, live)),
            DesktopCacheState::Absent
        );
        assert_eq!(
            desktop_cache_state(a, &serde_json::Map::new()),
            DesktopCacheState::Absent
        );
    }

    #[test]
    fn claude_codes_own_state_file_content_never_fails_the_inventory() {
        let dir = fixture();
        let state = "{\n  \"numStartups\": 12,\n  \"additionalModelCostsCache\": {\"m\": {\"promptCacheReadTokens\": 0.3}},\n  \"cachedFeatureFlags\": {\"banner\": \"Extra credit \u{2014} \u{2026}\"},\n  \"oauthAccount\": {\n    \"accountUuid\": \"11111111-1111-1111-1111-111111111111\",\n    \"organizationUuid\": \"33333333-3333-3333-3333-333333333333\",\n    \"emailAddress\": \"user@example.test\",\n    \"displayName\": \"Jos\u{e9}\",\n    \"organizationName\": \"Jos\u{e9}\u{2019}s Organization\"\n  }\n}\n";
        std::fs::write(dir.path().join(".claude.json"), state).unwrap();
        let home = dir.path().to_string_lossy().to_string();
        let out =
            run(&json!({"version":1,"action":"inventory","provider":"claude","homeDir":home}))
                .expect("inventory");
        assert!(out.get("failed").is_none(), "{out}");
        let candidates = out["candidates"].as_array().expect("candidates");
        assert_eq!(candidates.len(), 1, "{out}");
        assert_eq!(candidates[0]["email"], "user@example.test");
        assert!(!out.to_string().contains("Jos"));
    }

    #[test]
    fn t3_settings_with_non_ascii_names_still_find_the_t3_claude_home() {
        let dir = fixture();
        let home = dir.path();
        let t3 = home.join(".claude-t3/me");
        write(
            &t3.join(".claude.json"),
            json!({"oauthAccount":{"accountUuid":"22222222-2222-2222-2222-222222222222",
                "organizationUuid":"44444444-4444-4444-4444-444444444444","emailAddress":"me@example.test"}}),
        );
        write(
            &t3.join(".credentials.json"),
            json!({"claudeAiOauth":{"accessToken":"synthetic-token-2","expiresAt":1,"subscriptionType":"max"}}),
        );
        let settings = format!(
            "{{\"ratio\": 0.5, \"providerInstances\": {{\"claude_me\": {{\"driver\": \"claudeAgent\", \"displayName\": \"Claude \u{b7} me\", \"config\": {{\"homePath\": {}}}}}}}}}",
            serde_json::to_string(&t3.to_string_lossy()).unwrap()
        );
        std::fs::create_dir_all(home.join(".t3/userdata")).unwrap();
        std::fs::write(home.join(".t3/userdata/settings.json"), settings).unwrap();
        let out = run(
            &json!({"version":1,"action":"inventory","provider":"claude",
            "homeDir":home.to_string_lossy()}),
        )
        .expect("inventory");
        assert!(out.get("failed").is_none(), "{out}");
        let emails: Vec<_> = out["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["email"].as_str().unwrap().to_owned())
            .collect();
        assert!(emails.contains(&"me@example.test".to_owned()), "{out}");
        assert!(emails.contains(&"user@example.test".to_owned()), "{out}");
    }

    #[test]
    fn claude_credentials_with_floats_and_non_ascii_text_still_give_the_login() {
        let dir = fixture();
        std::fs::write(
            dir.path().join(".claude/.credentials.json"),
            "{\"claudeAiOauth\":{\"accessToken\":\"synthetic-token\",\"expiresAt\":1,\"subscriptionType\":\"max\",\"ratio\":0.25,\"label\":\"caf\u{e9}\"}}",
        )
        .unwrap();
        let home = dir.path().to_string_lossy().to_string();
        let out =
            run(&json!({"version":1,"action":"inventory","provider":"claude","homeDir":home}))
                .expect("inventory");
        assert!(out.get("failed").is_none(), "{out}");
        assert_eq!(out["candidates"].as_array().map(Vec::len), Some(1), "{out}");
    }

    #[test]
    fn an_unparsable_claude_state_file_is_an_unread_inventory() {
        let dir = fixture();
        std::fs::write(dir.path().join(".claude.json"), b"{\"oauthAccount\": ").unwrap();
        let home = dir.path().to_string_lossy().to_string();
        let out =
            run(&json!({"version":1,"action":"inventory","provider":"claude","homeDir":home}))
                .expect("inventory");
        assert!(out.get("failed").is_none(), "{out}");
        assert_eq!(out["candidates"], json!([]), "{out}");
        assert_eq!(
            out["incompleteSelectors"],
            json!(["claude-profile:default", "discover"]),
            "{out}"
        );
    }

    #[test]
    fn expired_cli_login_needs_sign_in_without_provider_io() {
        let dir = fixture();
        let home = dir.path().to_string_lossy().to_string();
        let inventory =
            run(&json!({"version":1,"action":"inventory","provider":"claude","homeDir":home}))
                .expect("inventory");
        let wanted = inventory["candidates"][0].clone();
        let out = run(&json!({"version":1,"action":"collect","provider":"claude","homeDir":home,"candidate":wanted}))
            .expect("collect");
        assert_ne!(out, proof::fallback());
        assert_eq!(out["failureCode"], "needs_sign_in");
        assert!(
            out.get("claudeHttp").is_none(),
            "no provider request was made"
        );
    }

    fn server_with(
        responses: Vec<(&'static str, String)>,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let worker = std::thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            let mut seen = vec![];
            for (status, body) in responses {
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(_) if std::time::Instant::now() < deadline => {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        Err(_) => return seen,
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut input = vec![0; 8192];
                let size = stream.read(&mut input).unwrap();
                seen.push(String::from_utf8_lossy(&input[..size]).into_owned());
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(reply.as_bytes()).unwrap();
            }
            seen
        });
        (format!("http://{addr}"), worker)
    }
    fn live_fixture() -> tempfile::TempDir {
        let dir = fixture();
        write(
            &dir.path().join(".claude/.credentials.json"),
            json!({"claudeAiOauth":{"accessToken":"synthetic-token","expiresAt":9_000_000_000_000_i64,"subscriptionType":"pro"}}),
        );
        dir
    }
    fn collect_against(home: &Path, profile: Value) -> (Value, Vec<String>) {
        let prepaid = json!({"amount":2500,"currency":"USD","next_expires_at":null});
        collect_with(home, profile, ("200 OK", prepaid.to_string()))
    }
    fn collect_with(
        home: &Path,
        profile: Value,
        prepaid: (&'static str, String),
    ) -> (Value, Vec<String>) {
        let usage = json!({"five_hour":{"utilization":12,"resets_at":"2026-11-26T20:00:00Z"},
            "cedar_ember":{"eligible":true,"grants":[{"resets_left":1,"resets_total":1,"paused":false}]},
            "juniper_tide":{"eligible":true,"available":true,"resets_per_week":1,"next_available_at":null}});
        let (origin, worker) = server_with(vec![
            ("200 OK", profile.to_string()),
            ("200 OK", usage.to_string()),
            prepaid,
        ]);
        crate::claude_usage::http::TEST_ORIGIN.with(|o| *o.borrow_mut() = Some(origin));
        let home = home.to_string_lossy().to_string();
        let inventory =
            run(&json!({"version":1,"action":"inventory","provider":"claude","homeDir":home}))
                .unwrap();
        let wanted = inventory["candidates"][0].clone();
        let out = run(&json!({"version":1,"action":"collect","provider":"claude","homeDir":home,"candidate":wanted})).unwrap();
        crate::claude_usage::http::TEST_ORIGIN.with(|o| *o.borrow_mut() = None);
        (out, worker.join().unwrap())
    }

    #[test]
    fn verified_profile_collects_native_quota_and_plan_class() {
        let dir = live_fixture();
        let profile = json!({"account":{"uuid":"11111111-1111-1111-1111-111111111111","email":"user@example.test","has_claude_max":true},
            "organization":{"uuid":"33333333-3333-3333-3333-333333333333","rate_limit_tier":"default_claude_max_20x"}});
        let (out, requests) = collect_against(dir.path(), profile);
        assert_eq!(out["failureCode"], Value::Null, "{out}");
        let sample = &out["sample"];
        let keys: Vec<&str> = sample["windows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w["key"].as_str().unwrap())
            .collect();
        assert_eq!(
            keys,
            [
                "five_hour",
                "reset_credits_available",
                "reset_credit_available_grant_1",
                "session_reset_allowance",
                "prepaid_balance"
            ]
        );
        let prepaid = &sample["windows"].as_array().unwrap()[4];
        assert_eq!(prepaid["remaining"], json!(25.0), "{prepaid}");
        assert_eq!(prepaid["unit"], "USD", "{prepaid}");
        assert_eq!(sample["planClass"], "max");
        assert_eq!(sample["optionalExtras"]["resetCredits"], "ok");
        assert_eq!(sample["optionalExtras"]["prepaidBalance"], "ok");
        assert!(
            sample["optionalExtrasContext"]
                .as_str()
                .is_some_and(|c| c.len() == 64)
        );
        let stages: Vec<_> = out["claudeHttp"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o["stage"].as_str().unwrap())
            .collect();
        assert_eq!(stages, ["oauth_profile", "oauth_usage", "optional_web"]);
        assert!(!out.to_string().contains("synthetic-token"));
        assert!(requests[0].starts_with("GET /api/oauth/profile "));
        assert!(requests[1].starts_with("GET /api/oauth/usage?cedar_ember=1&at_wall=1 "));
        assert!(requests[2].starts_with(
            "GET /api/oauth/organizations/33333333-3333-3333-3333-333333333333/prepaid/credits "
        ));
        assert!(
            requests[2]
                .to_ascii_lowercase()
                .contains("x-organization-uuid: 33333333-3333-3333-3333-333333333333")
        );
        assert!(
            requests[0].contains("authorization: Bearer synthetic-token")
                || requests[0].contains("Authorization: Bearer synthetic-token")
        );
    }

    fn max_profile() -> Value {
        json!({"account":{"uuid":"11111111-1111-1111-1111-111111111111","email":"user@example.test","has_claude_max":true},
            "organization":{"uuid":"33333333-3333-3333-3333-333333333333","rate_limit_tier":"default_claude_max_20x"}})
    }

    #[test]
    fn an_unread_prepaid_balance_stays_unavailable_and_keeps_the_quota() {
        let dir = live_fixture();
        let (out, _) = collect_with(
            dir.path(),
            max_profile(),
            ("500 Internal Server Error", "{}".into()),
        );
        assert_eq!(out["failureCode"], Value::Null, "{out}");
        let sample = &out["sample"];
        assert_eq!(sample["optionalExtras"]["prepaidBalance"], "unavailable");
        assert!(
            !sample["windows"]
                .as_array()
                .unwrap()
                .iter()
                .any(|w| w["key"] == "prepaid_balance"),
            "never a zero balance"
        );
        assert!(
            sample["windows"]
                .as_array()
                .unwrap()
                .iter()
                .any(|w| w["key"] == "five_hour")
        );
    }

    #[test]
    fn a_rate_limited_prepaid_read_holds_the_account_but_keeps_the_sample() {
        let dir = live_fixture();
        let (out, _) = collect_with(
            dir.path(),
            max_profile(),
            ("429 Too Many Requests\r\nRetry-After: 7", "{}".into()),
        );
        assert_eq!(out["failureCode"], "rate_limited", "{out}");
        assert_eq!(out["retryAfterSeconds"], 7);
        assert_eq!(
            out["sample"]["optionalExtras"]["prepaidBalance"],
            "unavailable"
        );
        assert_eq!(out["sample"]["optionalExtras"]["resetCredits"], "ok");
    }

    #[test]
    fn another_organization_is_an_identity_mismatch_before_usage() {
        let dir = live_fixture();
        let profile = json!({"account":{"uuid":"11111111-1111-1111-1111-111111111111","email":"user@example.test"},
            "organization":{"uuid":"44444444-4444-4444-4444-444444444444"}});
        let (out, _) = collect_against(dir.path(), profile);
        assert_eq!(out["failureCode"], "identity_mismatch");
        assert_eq!(
            out["claudeHttp"].as_array().unwrap().len(),
            1,
            "usage is never read"
        );
    }

    fn write_code_instance(root: &Path, account: &str, org: &str, address: &str, token: &str) {
        write(
            &root.join(".claude.json"),
            json!({"oauthAccount":{"accountUuid":account,"organizationUuid":org,"emailAddress":address}}),
        );
        write(
            &root.join(".credentials.json"),
            json!({"claudeAiOauth":{"accessToken":token,"expiresAt":9_000_000_000_000_i64,"subscriptionType":"max"}}),
        );
    }

    #[test]
    fn corrupt_claude_credentials_keeps_sibling_profile_and_marks_only_its_selector_incomplete() {
        let dir = fixture();
        let home = dir.path();
        let ccs = home.join(".ccs");
        write_code_instance(
            &ccs.join("instances/work"),
            "22222222-2222-2222-2222-222222222222",
            "44444444-4444-4444-4444-444444444444",
            "work@example.test",
            "synthetic-work-token",
        );
        let before = run(&json!({
            "version": 1,
            "action": "inventory",
            "provider": "claude",
            "homeDir": home.to_string_lossy(),
            "ccsDir": ccs.to_string_lossy(),
        }))
        .expect("baseline inventory");
        let default_candidate = before["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["email"] == "user@example.test")
            .cloned()
            .expect("default candidate");

        std::fs::write(
            home.join(".claude/.credentials.json"),
            b"{\"claudeAiOauth\": ",
        )
        .unwrap();
        let out = run(&json!({
            "version": 1,
            "action": "inventory",
            "provider": "claude",
            "homeDir": home.to_string_lossy(),
            "ccsDir": ccs.to_string_lossy(),
        }))
        .expect("inventory");
        assert!(out.get("failed").is_none(), "{out}");
        let candidates = out["candidates"].as_array().expect("candidates");
        assert_eq!(candidates.len(), 1, "{out}");
        assert_eq!(candidates[0]["email"], "work@example.test");
        assert_eq!(candidates[0]["selectors"], json!(["claude-profile:work"]));
        let incomplete: Vec<&str> = out["incompleteSelectors"]
            .as_array()
            .expect("incompleteSelectors")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(incomplete, ["claude-profile:default", "discover"]);
        assert!(!out.to_string().contains("synthetic-work-token"));

        let collect = run(&json!({
            "version": 1,
            "action": "collect",
            "provider": "claude",
            "homeDir": home.to_string_lossy(),
            "ccsDir": ccs.to_string_lossy(),
            "candidate": default_candidate,
        }))
        .expect("collect");
        assert_eq!(collect["failureCode"], "unavailable", "{collect}");
    }

    #[test]
    fn corrupt_claude_json_keeps_sibling_profile_and_marks_only_its_selector_incomplete() {
        let dir = fixture();
        let home = dir.path();
        let ccs = home.join(".ccs");
        write_code_instance(
            &ccs.join("instances/work"),
            "22222222-2222-2222-2222-222222222222",
            "44444444-4444-4444-4444-444444444444",
            "work@example.test",
            "synthetic-work-token",
        );
        std::fs::write(home.join(".claude.json"), b"{\"oauthAccount\": ").unwrap();
        let out = run(&json!({
            "version": 1,
            "action": "inventory",
            "provider": "claude",
            "homeDir": home.to_string_lossy(),
            "ccsDir": ccs.to_string_lossy(),
        }))
        .expect("inventory");
        assert!(out.get("failed").is_none(), "{out}");
        let candidates = out["candidates"].as_array().expect("candidates");
        assert_eq!(candidates.len(), 1, "{out}");
        assert_eq!(candidates[0]["email"], "work@example.test");
        let incomplete: Vec<&str> = out["incompleteSelectors"]
            .as_array()
            .expect("incompleteSelectors")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(incomplete, ["claude-profile:default", "discover"]);
        assert!(!out.to_string().contains("synthetic-work-token"));
    }

    #[test]
    fn corrupt_t3_settings_marks_only_t3_incomplete() {
        let dir = fixture();
        let home = dir.path();
        let ccs = home.join(".ccs");
        write_code_instance(
            &ccs.join("instances/work"),
            "22222222-2222-2222-2222-222222222222",
            "44444444-4444-4444-4444-444444444444",
            "work@example.test",
            "synthetic-work-token",
        );
        std::fs::create_dir_all(home.join(".t3/userdata")).unwrap();
        std::fs::write(
            home.join(".t3/userdata/settings.json"),
            b"{\"providerInstances\": ",
        )
        .unwrap();
        let out = run(&json!({
            "version": 1,
            "action": "inventory",
            "provider": "claude",
            "homeDir": home.to_string_lossy(),
            "ccsDir": ccs.to_string_lossy(),
        }))
        .expect("inventory");
        assert!(out.get("failed").is_none(), "{out}");
        let mut emails: Vec<&str> = out["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|c| c["email"].as_str())
            .collect();
        emails.sort();
        assert_eq!(emails, ["user@example.test", "work@example.test"], "{out}");
        assert_eq!(out["incompleteSelectors"], json!(["t3"]), "{out}");
    }

    fn discovery_fixture_cache(
        _: &Path,
    ) -> Result<(String, serde_json::Map<String, Value>), crate::claude_usage::Unavailable> {
        let account = "11111111-1111-1111-1111-111111111111";
        let cache = (1..=4)
            .map(|i| {
                let key = format!(
                    "acct:{account}|22222222-2222-2222-2222-222222222222:33333333-3333-3333-3333-33333333333{i}:https://api.anthropic.com:user:profile"
                );
                (key, json!({"token":"synthetic-token","expiresAt":9_000_000_000_000_i64 + i}))
            })
            .collect();
        Ok((account.into(), cache))
    }

    fn discovery_fixture_inventory(home: &Path, claude_profile: Option<Value>) -> Value {
        let ctx = Context {
            provider: "claude".into(),
            platform: "windows",
            home: home.to_path_buf(),
            ccs: home.join(".ccs"),
            claude_profile,
        };
        proof::scope(|| inventory_with(&ctx, true, discovery_fixture_cache))
    }

    fn discovery_fixture_markers(root: &Path) {
        write(&root.join("config.json"), json!({}));
        write(&root.join("Local State"), json!({}));
    }

    #[cfg(unix)]
    #[test]
    fn desktop_discovery_reports_a_dangling_default_store_root() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        let store_parent = home.join("AppData/Local/Claude-Data");
        let store = store_parent.join("claude_pzs8sxrjxfjjc");
        std::fs::create_dir_all(&store_parent).unwrap();
        let inventory = || {
            discovery_fixture_inventory(
                &home,
                Some(json!({
                    "id": "default",
                    "email": "default@example.test",
                    "isDefault": true
                })),
            )
        };

        let absent = inventory();
        assert_eq!(absent["candidates"], json!([]));
        assert!(absent.get("incompleteSelectors").is_none());

        std::os::unix::fs::symlink(home.join("missing-store"), store).unwrap();
        let dangling = inventory();
        assert_eq!(dangling["candidates"], json!([]));
        assert_eq!(
            dangling["incompleteSelectors"],
            json!([
                "claude-desktop-profile:default",
                "claude-profile:default",
                "discover"
            ])
        );
    }

    #[cfg(unix)]
    #[test]
    fn desktop_discovery_allows_links_above_or_at_home_and_refuses_links_below_home_or_configured()
    {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let ccs = base.join("ccs");

        let real_users = base.join("real-users");
        let linked_users = base.join("linked-users");
        std::fs::create_dir_all(real_users.join("alice/AppData/Roaming/Claude-work")).unwrap();
        std::fs::create_dir_all(real_users.join("alice/custom-profile")).unwrap();
        std::os::unix::fs::symlink(&real_users, &linked_users).unwrap();
        let home_under_link = linked_users.join("alice");
        discovery_fixture_markers(&home_under_link.join("AppData/Roaming/Claude-work"));
        discovery_fixture_markers(&home_under_link.join("custom-profile"));

        let above =
            desktop_candidates_with(&home_under_link, &ccs, None, discovery_fixture_cache, false);
        assert_eq!(above.rows.len(), 4);
        assert!(above.incomplete.is_empty(), "{:?}", above.incomplete);

        let configured_profile = json!({
            "id": "cfg",
            "email": "cfg@example.test",
            "profilePath": home_under_link.join("custom-profile").to_string_lossy()
        });
        let configured = desktop_candidates_with(
            &home_under_link,
            &ccs,
            Some(&configured_profile),
            discovery_fixture_cache,
            false,
        );
        assert!(configured.selected_rows.is_empty());
        assert_eq!(configured.rows.len(), 4);
        let mut cfg_incomplete = configured.incomplete;
        cfg_incomplete.sort();
        cfg_incomplete.dedup();
        assert_eq!(
            cfg_incomplete,
            vec!["claude-desktop-profile:cfg", "claude-profile:cfg"]
        );

        let real_home = base.join("real-home");
        let linked_home = base.join("linked-home");
        std::fs::create_dir_all(real_home.join("AppData/Roaming/Claude")).unwrap();
        std::fs::create_dir_all(real_home.join("AppData/Roaming/Claude-work")).unwrap();
        std::os::unix::fs::symlink(&real_home, &linked_home).unwrap();
        discovery_fixture_markers(&linked_home.join("AppData/Roaming/Claude"));
        discovery_fixture_markers(&linked_home.join("AppData/Roaming/Claude-work"));
        let at_home =
            desktop_candidates_with(&linked_home, &ccs, None, discovery_fixture_cache, false);
        assert_eq!(at_home.rows.len(), 8);
        assert!(at_home.incomplete.is_empty(), "{:?}", at_home.incomplete);

        let home_below_store = base.join("home-below-store");
        let outside_store = base.join("outside-store");
        discovery_fixture_markers(&outside_store);
        discovery_fixture_markers(&home_below_store.join("AppData/Roaming/Claude-work"));
        std::fs::create_dir_all(home_below_store.join("AppData/Local/Claude-Data")).unwrap();
        std::os::unix::fs::symlink(
            &outside_store,
            home_below_store.join("AppData/Local/Claude-Data/claude_pzs8sxrjxfjjc"),
        )
        .unwrap();
        let below_store = desktop_candidates_with(
            &home_below_store,
            &ccs,
            None,
            discovery_fixture_cache,
            false,
        );
        assert_eq!(below_store.rows.len(), 4);
        let mut store_incomplete = below_store.incomplete;
        store_incomplete.sort();
        store_incomplete.dedup();
        assert_eq!(
            store_incomplete,
            vec![
                "claude-desktop-profile:default",
                "claude-profile:default",
                "discover"
            ]
        );

        let home_below = base.join("home-below");
        let outside = base.join("outside-profile");
        discovery_fixture_markers(&outside);
        std::fs::create_dir_all(home_below.join("AppData/Roaming")).unwrap();
        std::os::unix::fs::symlink(&outside, home_below.join("AppData/Roaming/Claude-linked"))
            .unwrap();
        let below_leaf =
            desktop_candidates_with(&home_below, &ccs, None, discovery_fixture_cache, false);
        assert!(below_leaf.rows.is_empty());
        let mut leaf_incomplete = below_leaf.incomplete;
        leaf_incomplete.sort();
        leaf_incomplete.dedup();
        assert_eq!(
            leaf_incomplete,
            vec!["claude-desktop-profile:*", "claude-profile:*"]
        );

        let home_appdata_link = base.join("home-appdata-link");
        let outside_appdata = base.join("outside-appdata");
        discovery_fixture_markers(&outside_appdata.join("Roaming/Claude-work"));
        std::fs::create_dir_all(&home_appdata_link).unwrap();
        std::os::unix::fs::symlink(&outside_appdata, home_appdata_link.join("AppData")).unwrap();
        let below_appdata = desktop_candidates_with(
            &home_appdata_link,
            &ccs,
            None,
            discovery_fixture_cache,
            false,
        );
        assert!(below_appdata.rows.is_empty());
        let mut appdata_incomplete = below_appdata.incomplete;
        appdata_incomplete.sort();
        appdata_incomplete.dedup();
        assert_eq!(
            appdata_incomplete,
            vec![
                "claude-desktop-profile:*",
                "claude-desktop-profile:default",
                "claude-profile:*",
                "claude-profile:default",
                "discover"
            ]
        );
    }

    #[test]
    fn desktop_discovery_reports_wrong_marker_type_and_accepts_missing_marker() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let work = home.join("AppData/Roaming/Claude-work");
        let missing = home.join("AppData/Roaming/Claude-missing");
        write(&work.join("config.json"), json!({}));
        write(&missing.join("config.json"), json!({}));
        std::fs::create_dir(work.join("Local State")).unwrap();

        let out = discovery_fixture_inventory(home, None);
        assert_eq!(out["candidates"], json!([]));
        assert_eq!(
            out["incompleteSelectors"],
            json!(["claude-desktop-profile:work", "claude-profile:work"])
        );
    }

    #[test]
    fn desktop_discovery_checks_for_a_damaged_marker_after_a_missing_one() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        std::fs::create_dir_all(home.join("AppData/Roaming/Claude-work/Local State")).unwrap();
        let out = discovery_fixture_inventory(home, None);
        assert_eq!(out["candidates"], json!([]));
        assert_eq!(
            out["incompleteSelectors"],
            json!(["claude-desktop-profile:work", "claude-profile:work"])
        );
    }

    #[test]
    fn desktop_discovery_prioritizes_the_selected_root_and_reports_omitted_roots() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        for i in 0..MAX_SOURCES {
            std::fs::create_dir_all(home.join(format!("AppData/Roaming/Claude-store-{i:02}")))
                .unwrap();
        }
        let custom = home.join("custom-store");
        discovery_fixture_markers(&custom);

        let out = discovery_fixture_inventory(
            home,
            Some(json!({
                "id": "selected",
                "email": "selected@example.test",
                "profilePath": custom.to_string_lossy()
            })),
        );
        assert_eq!(out["candidates"].as_array().unwrap().len(), 4);
        assert_eq!(out["candidates"][0]["email"], "selected@example.test");
        assert_eq!(
            out["incompleteSelectors"],
            json!([
                "claude-desktop-profile:store-61",
                "claude-desktop-profile:store-62",
                "claude-desktop-profile:store-63",
                "claude-profile:store-61",
                "claude-profile:store-62",
                "claude-profile:store-63"
            ])
        );
    }

    #[test]
    fn desktop_discovery_prioritizes_selected_candidates_and_reports_omitted_candidates() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        for i in 0..MAX_SOURCES / 4 {
            discovery_fixture_markers(&home.join(format!("AppData/Roaming/Claude-store-{i:02}")));
        }
        let custom = home.join("custom-store");
        discovery_fixture_markers(&custom);

        let out = discovery_fixture_inventory(
            home,
            Some(json!({
                "id": "selected",
                "email": "selected@example.test",
                "profilePath": custom.to_string_lossy()
            })),
        );
        let candidates = out["candidates"].as_array().unwrap();
        assert_eq!(candidates.len(), MAX_SOURCES);
        assert_eq!(
            candidates
                .iter()
                .filter(|row| row["email"] == "selected@example.test")
                .count(),
            4
        );
        assert_eq!(
            out["incompleteSelectors"],
            json!(["claude-desktop-profile:store-15", "claude-profile:store-15"])
        );
    }

    #[test]
    fn over_cap_dropped_row_adds_only_selectors_no_kept_row_carries() {
        let dir_all_kept = tempfile::tempdir().unwrap();
        let home_all_kept = dir_all_kept.path();
        let instances_all_kept = home_all_kept.join(".ccs/instances");
        for i in 0..(MAX_SOURCES - 2) {
            write_code_instance(
                &instances_all_kept.join(format!("inst-{i:02}")),
                &format!("22222222-2222-2222-2222-{i:012x}"),
                "44444444-4444-4444-4444-444444444444",
                &format!("inst-{i:02}@example.test"),
                &format!("synthetic-token-{i:02}"),
            );
        }
        discovery_fixture_markers(&home_all_kept.join("AppData/Roaming/Claude"));
        let out_all_kept = discovery_fixture_inventory(home_all_kept, None);
        assert_eq!(
            out_all_kept["candidates"].as_array().unwrap().len(),
            MAX_SOURCES
        );
        assert!(
            out_all_kept.get("incompleteSelectors").is_none(),
            "{out_all_kept}"
        );

        let dir_partial = tempfile::tempdir().unwrap();
        let home_partial = dir_partial.path();
        write(
            &home_partial.join(".claude.json"),
            json!({"oauthAccount":{
                "accountUuid":"11111111-1111-1111-1111-111111111111",
                "organizationUuid":"33333333-3333-3333-3333-333333333333",
                "emailAddress":"default-code@example.test"
            }}),
        );
        write(
            &home_partial.join(".claude/.credentials.json"),
            json!({"claudeAiOauth":{"accessToken":"synthetic-default","expiresAt":9_000_000_000_000_i64,"subscriptionType":"max"}}),
        );
        let instances_partial = home_partial.join(".ccs/instances");
        for i in 0..(MAX_SOURCES - 1) {
            write_code_instance(
                &instances_partial.join(format!("inst-{i:02}")),
                &format!("22222222-2222-2222-2222-{i:012x}"),
                "44444444-4444-4444-4444-444444444444",
                &format!("inst-{i:02}@example.test"),
                &format!("synthetic-token-{i:02}"),
            );
        }
        discovery_fixture_markers(&home_partial.join("AppData/Roaming/Claude"));
        let out_partial = discovery_fixture_inventory(home_partial, None);
        assert_eq!(
            out_partial["candidates"].as_array().unwrap().len(),
            MAX_SOURCES
        );
        assert_eq!(
            out_partial["incompleteSelectors"],
            json!(["claude-desktop-profile:default"]),
            "{out_partial}"
        );
    }

    #[test]
    fn two_desktop_profiles_survive_corrupt_credentials_and_claude_json() {
        fn test_decrypt(
            root: &Path,
        ) -> Result<(String, serde_json::Map<String, Value>), crate::claude_usage::Unavailable>
        {
            let config = desktop::read_json(&root.join("config.json"))?;
            let _state = desktop::read_json(&root.join("Local State"))?;
            let account = config
                .get("lastKnownAccountUuid")
                .and_then(Value::as_str)
                .filter(|a| desktop::is_uuid(a))
                .ok_or(crate::claude_usage::Unavailable::new("needs_sign_in"))?
                .to_owned();
            let cache = config
                .get("testCache")
                .and_then(Value::as_object)
                .cloned()
                .ok_or(crate::claude_usage::Unavailable::new("unavailable"))?;
            Ok((account, cache))
        }
        let write_desktop = |dir: &Path, account: &str, org: &str, token: &str| {
            let key = format!(
                "acct:{account}|22222222-2222-2222-2222-222222222222:{org}:https://api.anthropic.com:user:profile"
            );
            write(
                &dir.join("Local State"),
                json!({"os_crypt":{"encrypted_key":"synthetic"}}),
            );
            write(
                &dir.join("config.json"),
                json!({
                    "lastKnownAccountUuid": account,
                    "testCache": { key: { "token": token, "expiresAt": 9_000_000_000_000_i64 } }
                }),
            );
        };

        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let ccs = home.join(".ccs");
        let default_dir = home.join("AppData/Roaming/Claude");
        let work_dir = home.join("AppData/Roaming/Claude-work");
        write_desktop(
            &default_dir,
            "11111111-1111-1111-1111-111111111111",
            "33333333-3333-3333-3333-333333333333",
            "synthetic-desktop-default",
        );
        write_desktop(
            &work_dir,
            "55555555-5555-5555-5555-555555555555",
            "66666666-6666-6666-6666-666666666666",
            "synthetic-desktop-work",
        );
        write(
            &ccs.join("claude-desktop-profiles.json"),
            json!({
                "version": 1,
                "profiles": [
                    {"id":"default","email":"personal@example.test","windows":{"isDefault":true,"profilePath":default_dir.to_string_lossy()}},
                    {"id":"work","email":"work@example.test","windows":{"isDefault":false,"profilePath":work_dir.to_string_lossy()}}
                ]
            }),
        );
        let ctx = Context {
            provider: "claude".into(),
            platform: "windows",
            home: home.to_path_buf(),
            ccs: ccs.clone(),
            claude_profile: None,
        };
        let inv = || proof::scope(|| inventory_with(&ctx, true, test_decrypt));

        let baseline = inv();
        assert_ne!(baseline, proof::fallback(), "{baseline}");
        assert!(baseline.get("incompleteSelectors").is_none(), "{baseline}");
        let mut emails: Vec<&str> = baseline["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|c| c["email"].as_str())
            .collect();
        emails.sort();
        assert_eq!(emails, ["personal@example.test", "work@example.test"]);

        write(
            &home.join(".claude.json"),
            json!({"oauthAccount":{"accountUuid":"77777777-7777-7777-7777-777777777777",
                "organizationUuid":"88888888-8888-8888-8888-888888888888","emailAddress":"other@example.test"}}),
        );
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::write(
            home.join(".claude/.credentials.json"),
            b"{\"claudeAiOauth\": ",
        )
        .unwrap();
        let with_bad_creds = inv();
        assert_ne!(with_bad_creds, proof::fallback(), "{with_bad_creds}");
        let mut emails: Vec<&str> = with_bad_creds["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|c| c["email"].as_str())
            .collect();
        emails.sort();
        assert_eq!(
            emails,
            ["personal@example.test", "work@example.test"],
            "{with_bad_creds}"
        );
        assert_eq!(
            with_bad_creds["incompleteSelectors"],
            json!(["claude-profile:default", "discover"]),
            "{with_bad_creds}"
        );

        std::fs::write(home.join(".claude.json"), b"{\"oauthAccount\": ").unwrap();
        let with_bad_state = inv();
        assert_ne!(with_bad_state, proof::fallback(), "{with_bad_state}");
        let mut emails: Vec<&str> = with_bad_state["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|c| c["email"].as_str())
            .collect();
        emails.sort();
        assert_eq!(
            emails,
            ["personal@example.test", "work@example.test"],
            "{with_bad_state}"
        );
        assert_eq!(
            with_bad_state["incompleteSelectors"],
            json!(["claude-profile:default", "discover"]),
            "{with_bad_state}"
        );

        std::fs::write(work_dir.join("config.json"), b"{\"lastKnownAccountUuid\": ").unwrap();
        let with_bad_work = inv();
        assert_ne!(with_bad_work, proof::fallback(), "{with_bad_work}");
        let rows = with_bad_work["candidates"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "{with_bad_work}");
        assert_eq!(rows[0]["email"], "personal@example.test");
        assert_eq!(
            with_bad_work["incompleteSelectors"],
            json!([
                "claude-desktop-profile:work",
                "claude-profile:default",
                "claude-profile:work",
                "discover"
            ]),
            "{with_bad_work}"
        );
    }

    #[test]
    fn a_shared_default_selector_keeps_the_live_desktop_login_beside_an_absent_or_expired_root() {
        fn fixture_decrypt(
            root: &Path,
        ) -> Result<(String, serde_json::Map<String, Value>), crate::claude_usage::Unavailable>
        {
            let config = desktop::read_json(&root.join("config.json"))?;
            desktop::read_json(&root.join("Local State"))?;
            let account = config
                .get("lastKnownAccountUuid")
                .and_then(Value::as_str)
                .filter(|a| desktop::is_uuid(a))
                .ok_or(crate::claude_usage::Unavailable::new("needs_sign_in"))?
                .to_owned();
            let cache = config
                .get("testCache")
                .and_then(Value::as_object)
                .cloned()
                .ok_or(crate::claude_usage::Unavailable::new("unavailable"))?;
            Ok((account, cache))
        }
        let write_desktop = |dir: &Path, account: &str, entry_account: &str, expires: i64| {
            let key = format!(
                "acct:{entry_account}|22222222-2222-2222-2222-222222222222:33333333-3333-3333-3333-333333333333:https://api.anthropic.com:user:profile"
            );
            write(
                &dir.join("Local State"),
                json!({"os_crypt":{"encrypted_key":"synthetic"}}),
            );
            write(
                &dir.join("config.json"),
                json!({
                    "lastKnownAccountUuid": account,
                    "testCache": { key: { "token": "synthetic-desktop-token", "expiresAt": expires } }
                }),
            );
        };
        const LIVE: &str = "11111111-1111-1111-1111-111111111111";
        const LEGACY: &str = "55555555-5555-5555-5555-555555555555";
        const OTHER: &str = "77777777-7777-7777-7777-777777777777";
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let ccs = home.join(".ccs");
        let live_dir = home.join("AppData/Roaming/Claude-home");
        let legacy_dir = home.join("AppData/Roaming/Claude");
        write_desktop(&live_dir, LIVE, LIVE, 9_000_000_000_000);
        write(
            &ccs.join("claude-desktop-profiles.json"),
            json!({
                "version": 1,
                "profiles": [
                    {"id":"home","email":"home@example.test","windows":{"isDefault":true,"profilePath":live_dir.to_string_lossy()}}
                ]
            }),
        );
        let ctx = Context {
            provider: "claude".into(),
            platform: "windows",
            home: home.to_path_buf(),
            ccs,
            claude_profile: None,
        };
        let inv = || proof::scope(|| inventory_with(&ctx, true, fixture_decrypt));
        let live_row = |out: &Value| {
            let rows = out["candidates"].as_array().unwrap();
            assert_eq!(rows.len(), 1, "{out}");
            assert_eq!(rows[0]["email"], "home@example.test", "{out}");
            let selectors: Vec<&str> = rows[0]["selectors"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .collect();
            assert!(selectors.contains(&"claude-profile:default"), "{out}");
            assert!(selectors.contains(&"claude-profile:home"), "{out}");
        };

        let alone = inv();
        live_row(&alone);
        assert!(alone.get("incompleteSelectors").is_none(), "{alone}");
        assert!(alone.get("signInNeededSelectors").is_none(), "{alone}");

        write_desktop(&legacy_dir, LEGACY, OTHER, 9_000_000_000_000);
        let absent = inv();
        live_row(&absent);
        assert_eq!(
            absent["incompleteSelectors"],
            json!([
                "claude-desktop-profile:default",
                "claude-profile:default",
                "discover"
            ]),
            "{absent}"
        );
        assert!(absent.get("signInNeededSelectors").is_none(), "{absent}");

        write_desktop(&legacy_dir, LEGACY, LEGACY, 1_000);
        let expired = inv();
        let rows = expired["candidates"].as_array().unwrap();
        assert!(
            rows.iter().any(|r| r["email"] == "home@example.test"
                && r["selectors"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("claude-profile:default"))),
            "{expired}"
        );
        assert_eq!(
            expired["signInNeededSelectors"],
            json!(["claude-desktop-profile:default", "claude-profile:default"]),
            "{expired}"
        );
        assert!(expired.get("incompleteSelectors").is_none(), "{expired}");
    }

    #[cfg(windows)]
    #[allow(unsafe_code)]
    #[test]
    fn windows_two_desktop_profiles_survive_corrupt_claude_code_files() {
        use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
        use windows_sys::Win32::{
            Foundation::LocalFree,
            Security::Cryptography::{
                CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData,
            },
        };
        let write_desktop_profile = |dir: &Path, account: &str, org: &str, token: &str| {
            let key = [5u8; 32];
            let input = CRYPT_INTEGER_BLOB {
                cbData: 32,
                pbData: key.as_ptr() as *mut u8,
            };
            let mut out = CRYPT_INTEGER_BLOB {
                cbData: 0,
                pbData: std::ptr::null_mut(),
            };
            let ok = unsafe {
                CryptProtectData(
                    &input,
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut out,
                )
            };
            assert_ne!(ok, 0);
            let wrapped =
                unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
            unsafe { LocalFree(out.pbData as _) };
            let b64 = base64::engine::general_purpose::STANDARD;
            let entry_key = format!(
                "acct:{account}|22222222-2222-2222-2222-222222222222:{org}:https://api.anthropic.com:user:profile"
            );
            let mut cache = serde_json::to_vec(
                &json!({entry_key: {"token": token, "expiresAt": 9_000_000_000_000_i64}}),
            )
            .unwrap();
            let nonce = [1u8; 12];
            LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &key).unwrap())
                .seal_in_place_append_tag(
                    Nonce::assume_unique_for_key(nonce),
                    Aad::empty(),
                    &mut cache,
                )
                .unwrap();
            let mut blob = b"v10".to_vec();
            blob.extend_from_slice(&nonce);
            blob.extend_from_slice(&cache);
            let mut dpapi = b"DPAPI".to_vec();
            dpapi.extend_from_slice(&wrapped);
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(
                dir.join("Local State"),
                json!({"os_crypt":{"encrypted_key": b64.encode(dpapi)}}).to_string(),
            )
            .unwrap();
            std::fs::write(
                dir.join("config.json"),
                json!({"lastKnownAccountUuid": account, "oauth:tokenCacheV2": b64.encode(blob)})
                    .to_string(),
            )
            .unwrap();
        };

        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let ccs = home.join(".ccs");
        let default_dir = home.join("AppData/Roaming/Claude");
        let work_dir = home.join("AppData/Roaming/Claude-work");
        write_desktop_profile(
            &default_dir,
            "11111111-1111-1111-1111-111111111111",
            "33333333-3333-3333-3333-333333333333",
            "synthetic-desktop-default",
        );
        write_desktop_profile(
            &work_dir,
            "55555555-5555-5555-5555-555555555555",
            "66666666-6666-6666-6666-666666666666",
            "synthetic-desktop-work",
        );
        write(
            &ccs.join("claude-desktop-profiles.json"),
            json!({
                "version": 1,
                "profiles": [
                    {"id":"default","email":"personal@example.test","windows":{"isDefault":true,"profilePath":default_dir.to_string_lossy()}},
                    {"id":"work","email":"work@example.test","windows":{"isDefault":false,"profilePath":work_dir.to_string_lossy()}}
                ]
            }),
        );

        let inv = || {
            run(&json!({
                "version": 1,
                "action": "inventory",
                "provider": "claude",
                "homeDir": home.to_string_lossy(),
                "ccsDir": ccs.to_string_lossy(),
            }))
            .expect("inventory")
        };

        let baseline = inv();
        assert!(baseline.get("failed").is_none(), "{baseline}");
        assert_eq!(
            baseline["candidates"].as_array().map(Vec::len),
            Some(2),
            "{baseline}"
        );

        write(
            &home.join(".claude.json"),
            json!({"oauthAccount":{"accountUuid":"77777777-7777-7777-7777-777777777777",
                "organizationUuid":"88888888-8888-8888-8888-888888888888","emailAddress":"other@example.test"}}),
        );
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::write(
            home.join(".claude/.credentials.json"),
            b"{\"claudeAiOauth\": ",
        )
        .unwrap();
        let with_bad_creds = inv();
        assert!(with_bad_creds.get("failed").is_none(), "{with_bad_creds}");
        assert_eq!(
            with_bad_creds["candidates"].as_array().map(Vec::len),
            Some(2),
            "{with_bad_creds}"
        );
        assert_eq!(
            with_bad_creds["incompleteSelectors"],
            json!(["claude-profile:default", "discover"]),
            "{with_bad_creds}"
        );

        std::fs::write(home.join(".claude.json"), b"{\"oauthAccount\": ").unwrap();
        let with_bad_state = inv();
        assert!(with_bad_state.get("failed").is_none(), "{with_bad_state}");
        assert_eq!(
            with_bad_state["candidates"].as_array().map(Vec::len),
            Some(2),
            "{with_bad_state}"
        );
        assert_eq!(
            with_bad_state["incompleteSelectors"],
            json!(["claude-profile:default", "discover"]),
            "{with_bad_state}"
        );

        std::fs::write(work_dir.join("config.json"), b"{\"lastKnownAccountUuid\": ").unwrap();
        let with_bad_work = inv();
        assert!(with_bad_work.get("failed").is_none(), "{with_bad_work}");
        let rows = with_bad_work["candidates"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "{with_bad_work}");
        assert_eq!(rows[0]["email"], "personal@example.test");
        assert_eq!(
            with_bad_work["incompleteSelectors"],
            json!([
                "claude-desktop-profile:work",
                "claude-profile:default",
                "claude-profile:work",
                "discover"
            ]),
            "{with_bad_work}"
        );
    }

    fn header_value(request: &str, name: &str) -> Option<String> {
        let prefix = format!("{}:", name.to_ascii_lowercase());
        request.lines().find_map(|line| {
            let trimmed = line.trim_end_matches('\r');
            let lower = trimmed.to_ascii_lowercase();
            lower
                .strip_prefix(&prefix)
                .map(|_| trimmed[prefix.len()..].trim().to_owned())
        })
    }

    fn dynamic_server(
        count: usize,
        respond: impl Fn(&str) -> (&'static str, String) + Send + 'static,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let worker = std::thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            let mut seen = vec![];
            for _ in 0..count {
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(_) if std::time::Instant::now() < deadline => {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        Err(_) => return seen,
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut input = vec![0; 8192];
                let size = stream.read(&mut input).unwrap();
                let raw = String::from_utf8_lossy(&input[..size]).into_owned();
                let (status, body) = respond(&raw);
                seen.push(raw);
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(reply.as_bytes()).unwrap();
            }
            seen
        });
        (format!("http://{addr}"), worker)
    }

    struct OriginGuard;
    impl Drop for OriginGuard {
        fn drop(&mut self) {
            crate::claude_usage::http::TEST_ORIGIN.with(|o| *o.borrow_mut() = None);
        }
    }

    #[test]
    fn usage_read_sends_claude_code_client_name_so_cedar_ember_grants_return() {
        let dir = live_fixture();
        std::fs::create_dir_all(dir.path().join(".local/share/claude/versions/2.1.334")).unwrap();
        let profile = max_profile().to_string();
        let prepaid = json!({"amount":2500,"currency":"USD","next_expires_at":null}).to_string();
        let (origin, worker) = dynamic_server(3, move |req| {
            let line = req.lines().next().unwrap_or("");
            if line.starts_with("GET /api/oauth/profile ") {
                ("200 OK", profile.clone())
            } else if line.starts_with("GET /api/oauth/usage") {
                let ua = header_value(req, "user-agent").unwrap_or_default();
                let cedar = if ua == "claude-cli/2.1.334 (external, cli)" {
                    json!({"eligible":true,"grants":[{"id":"g1","resets_left":1,"resets_total":1,"paused":false,"usable_now":true,"clears":["seven_day"]}]})
                } else {
                    json!({"eligible":false,"ineligible_reason":"surface","grants":[]})
                };
                (
                    "200 OK",
                    json!({"seven_day":{"utilization":10,"resets_at":"2026-12-10T20:00:00Z"},"cedar_ember":cedar}).to_string(),
                )
            } else {
                ("200 OK", prepaid.clone())
            }
        });
        crate::claude_usage::http::TEST_ORIGIN.with(|o| *o.borrow_mut() = Some(origin));
        let _guard = OriginGuard;
        let home = dir.path().to_string_lossy().to_string();
        let inventory =
            run(&json!({"version":1,"action":"inventory","provider":"claude","homeDir":home}))
                .unwrap();
        let wanted = inventory["candidates"][0].clone();
        let out = run(&json!({"version":1,"action":"collect","provider":"claude","homeDir":home,"candidate":wanted})).unwrap();
        let requests = worker.join().unwrap();
        let sample = &out["sample"];
        let windows = sample["windows"].as_array().unwrap();
        let available = windows
            .iter()
            .find(|w| w["key"] == "reset_credits_available")
            .expect("reset_credits_available");
        assert_eq!(available["remaining"], json!(1));
        assert!(
            windows
                .iter()
                .any(|w| w["key"] == "reset_credit_available_grant_1"),
            "{windows:?}"
        );
        assert_eq!(sample["optionalExtras"]["resetCredits"], "ok");
        assert!(sample.get("resetIneligibleReason").is_none(), "{sample}");
        assert_eq!(
            header_value(&requests[0], "user-agent").as_deref(),
            Some("CCS-ReadOnly-Usage/1.0")
        );
        assert_eq!(
            header_value(&requests[1], "user-agent").as_deref(),
            Some("claude-cli/2.1.334 (external, cli)")
        );
        assert_eq!(
            header_value(&requests[2], "user-agent").as_deref(),
            Some("CCS-ReadOnly-Usage/1.0")
        );
    }

    #[test]
    fn ineligible_cedar_ember_carries_allowlisted_reason_and_invents_no_resets() {
        let dir = live_fixture();
        let home = dir.path().to_string_lossy().to_string();
        let inventory =
            run(&json!({"version":1,"action":"inventory","provider":"claude","homeDir":home}))
                .unwrap();
        let wanted = inventory["candidates"][0].clone();
        for (raw_reason, expected) in [
            (Some("surface"), Some("surface")),
            (Some("cli_version"), Some("cli_version")),
            (Some("provider_secret_text"), Some("other")),
            (None, None),
        ] {
            let usage = match raw_reason {
                Some(reason) => json!({
                    "seven_day":{"utilization":10,"resets_at":"2026-12-10T20:00:00Z"},
                    "cedar_ember":{"eligible":false,"ineligible_reason":reason,"grants":[]}
                }),
                None => json!({"seven_day":{"utilization":10,"resets_at":"2026-12-10T20:00:00Z"}}),
            };
            let (origin, worker) = server_with(vec![
                ("200 OK", max_profile().to_string()),
                ("200 OK", usage.to_string()),
                (
                    "200 OK",
                    json!({"amount":2500,"currency":"USD"}).to_string(),
                ),
            ]);
            crate::claude_usage::http::TEST_ORIGIN.with(|o| *o.borrow_mut() = Some(origin));
            let _guard = OriginGuard;
            let out = run(&json!({"version":1,"action":"collect","provider":"claude","homeDir":home,"candidate":wanted})).unwrap();
            worker.join().unwrap();
            let sample = &out["sample"];
            assert_eq!(sample["optionalExtras"]["resetCredits"], "unavailable");
            assert!(
                !sample["windows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|w| w["key"].as_str().is_some_and(
                        |k| k == "reset_credits_available" || k.starts_with("reset_credit_")
                    )),
                "{sample}"
            );
            assert_eq!(
                sample.get("resetIneligibleReason").and_then(Value::as_str),
                expected,
                "raw={raw_reason:?} sample={sample}"
            );
            assert!(!out.to_string().contains("provider_secret_text"));
        }
    }

    #[test]
    fn expired_cli_login_is_never_rewritten_or_refreshed() {
        let dir = fixture();
        let home = dir.path().to_string_lossy().to_string();
        let credentials = dir.path().join(".claude/.credentials.json");
        let metadata = dir.path().join(".claude.json");
        let before_credentials = std::fs::read(&credentials).expect("credentials");
        let before_metadata = std::fs::read(&metadata).expect("metadata");
        let inventory =
            run(&json!({"version":1,"action":"inventory","provider":"claude","homeDir":home}))
                .expect("inventory");
        let wanted = inventory["candidates"][0].clone();
        let out = run(&json!({"version":1,"action":"collect","provider":"claude","homeDir":home,"candidate":wanted}))
            .expect("collect");
        assert_eq!(out["failureCode"], "needs_sign_in");
        assert!(
            out.get("claudeHttp").is_none(),
            "an expired login is skipped without a refresh call"
        );
        assert_eq!(
            std::fs::read(&credentials).expect("credentials"),
            before_credentials,
            "the credentials file is never rewritten"
        );
        assert_eq!(
            std::fs::read(&metadata).expect("metadata"),
            before_metadata,
            "the login metadata is never rewritten"
        );
    }

    fn own_login_fixture(dir: &Path, name: &str, expires_at: i64) {
        let root = dir.join(".ccs/claude-own-logins").join(name);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::create_dir_all(dir.join(".ccs/claude-own-logins"));
            let _ = std::fs::set_permissions(
                dir.join(".ccs/claude-own-logins"),
                std::fs::Permissions::from_mode(0o700),
            );
        }
        write(
            &root.join(".claude.json"),
            json!({"oauthAccount":{"accountUuid":"22222222-2222-2222-2222-222222222222",
                "organizationUuid":"44444444-4444-4444-4444-444444444444","emailAddress":"own@example.test"}}),
        );
        write(
            &root.join(".credentials.json"),
            json!({"claudeAiOauth":{"accessToken":"own-stale-token","refreshToken":"own-refresh-token",
                "expiresAt":expires_at,"subscriptionType":"max"}}),
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700));
            let _ = std::fs::set_permissions(
                root.join(".credentials.json"),
                std::fs::Permissions::from_mode(0o600),
            );
        }
    }

    #[test]
    fn aac_own_login_is_the_first_candidate_and_no_own_dir_means_no_own_candidate() {
        let dir = live_fixture();
        let home = dir.path().to_string_lossy().to_string();
        let out =
            run(&json!({"version":1,"action":"inventory","provider":"claude","homeDir":home}))
                .expect("inventory");
        let selectors: Vec<String> = out["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|c| c["selectors"].as_array().into_iter().flatten())
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        assert!(
            !selectors.iter().any(|v| v.starts_with("aac-own-login:")),
            "neighbor: no own login, Part 1 behavior {out}"
        );
        own_login_fixture(dir.path(), "gmail", 9_000_000_000_000);
        let out =
            run(&json!({"version":1,"action":"inventory","provider":"claude","homeDir":home}))
                .expect("inventory");
        let first = &out["candidates"][0];
        assert_eq!(first["email"], "own@example.test", "{out}");
        assert!(
            first["selectors"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v.as_str() == Some("aac-own-login:gmail")),
            "{out}"
        );
        assert!(!out.to_string().contains("own-stale-token"), "{out}");
    }

    #[test]
    fn near_expiry_own_login_refresh_rotates_only_the_own_file() {
        let dir = live_fixture();
        let now = crate::claude_usage::now_ms();
        own_login_fixture(dir.path(), "gmail", now + 60_000);
        let own_credentials = dir
            .path()
            .join(".ccs/claude-own-logins/gmail/.credentials.json");
        let live_credentials = dir.path().join(".claude/.credentials.json");
        let live_before = std::fs::read(&live_credentials).expect("live credentials");
        let usage = json!({"five_hour":{"utilization":12,"resets_at":"2026-11-26T20:00:00Z"},
            "cedar_ember":{"eligible":true,"grants":[]},
            "juniper_tide":{"eligible":false,"available":false,"resets_per_week":0,"next_available_at":null}});
        let profile = json!({"account":{"uuid":"22222222-2222-2222-2222-222222222222","email":"own@example.test","has_claude_max":true},
            "organization":{"uuid":"44444444-4444-4444-4444-444444444444","rate_limit_tier":"default_claude_max_20x"}});
        let rotated = json!({"access_token":"rotated-token","refresh_token":"rotated-refresh","expires_in":3600});
        let prepaid = json!({"amount":2500,"currency":"USD","next_expires_at":null});
        let (origin, worker) = server_with(vec![
            ("200 OK", rotated.to_string()),
            ("200 OK", profile.to_string()),
            ("200 OK", usage.to_string()),
            ("200 OK", prepaid.to_string()),
        ]);
        crate::claude_usage::http::TEST_ORIGIN.with(|o| *o.borrow_mut() = Some(origin));
        let home = dir.path().to_string_lossy().to_string();
        let inventory =
            run(&json!({"version":1,"action":"inventory","provider":"claude","homeDir":home}))
                .unwrap();
        let wanted = inventory["candidates"][0].clone();
        let out = run(&json!({"version":1,"action":"collect","provider":"claude","homeDir":home,"candidate":wanted})).unwrap();
        crate::claude_usage::http::TEST_ORIGIN.with(|o| *o.borrow_mut() = None);
        let requests = worker.join().unwrap();
        assert_eq!(out["failureCode"], Value::Null, "{out}");
        assert!(
            requests[0].starts_with("POST /v1/oauth/token "),
            "{requests:?}"
        );
        assert!(requests[0].contains("own-refresh-token"), "{requests:?}");
        assert!(requests[1].contains("rotated-token"), "{requests:?}");
        let stored: Value =
            serde_json::from_slice(&std::fs::read(&own_credentials).expect("own credentials"))
                .unwrap();
        assert_eq!(
            stored["claudeAiOauth"]["accessToken"], "rotated-token",
            "{stored}"
        );
        assert_eq!(
            stored["claudeAiOauth"]["refreshToken"], "rotated-refresh",
            "{stored}"
        );
        assert!(
            stored["claudeAiOauth"]["expiresAt"]
                .as_i64()
                .is_some_and(|e| e > now + 3_000_000),
            "{stored}"
        );
        assert_eq!(
            std::fs::read(&live_credentials).expect("live credentials"),
            live_before,
            "refresh never writes a live-session login file"
        );
        assert!(!out.to_string().contains("rotated-token"), "{out}");
    }

    #[test]
    fn failed_own_refresh_needs_sign_in_and_writes_nothing() {
        let dir = live_fixture();
        let now = crate::claude_usage::now_ms();
        own_login_fixture(dir.path(), "gmail", now + 60_000);
        let own_credentials = dir
            .path()
            .join(".ccs/claude-own-logins/gmail/.credentials.json");
        let live_credentials = dir.path().join(".claude/.credentials.json");
        let own_before = std::fs::read(&own_credentials).expect("own credentials");
        let live_before = std::fs::read(&live_credentials).expect("live credentials");
        let (origin, worker) = server_with(vec![("401 Unauthorized", "{}".to_owned())]);
        crate::claude_usage::http::TEST_ORIGIN.with(|o| *o.borrow_mut() = Some(origin));
        let home = dir.path().to_string_lossy().to_string();
        let inventory =
            run(&json!({"version":1,"action":"inventory","provider":"claude","homeDir":home}))
                .unwrap();
        let wanted = inventory["candidates"][0].clone();
        let out = run(&json!({"version":1,"action":"collect","provider":"claude","homeDir":home,"candidate":wanted})).unwrap();
        crate::claude_usage::http::TEST_ORIGIN.with(|o| *o.borrow_mut() = None);
        let requests = worker.join().unwrap();
        assert_eq!(out["failureCode"], "needs_sign_in", "{out}");
        assert_eq!(
            requests.len(),
            1,
            "one refresh attempt, no further provider calls: {requests:?}"
        );
        assert_eq!(
            std::fs::read(&own_credentials).expect("own credentials"),
            own_before
        );
        assert_eq!(
            std::fs::read(&live_credentials).expect("live credentials"),
            live_before
        );
    }

    #[test]
    fn own_login_profile_mismatch_is_refused() {
        let dir = live_fixture();
        let now = crate::claude_usage::now_ms();
        own_login_fixture(dir.path(), "gmail", now + 60_000);
        let usage = json!({"five_hour":{"utilization":12,"resets_at":"2026-11-26T20:00:00Z"}});
        let profile = json!({"account":{"uuid":"22222222-2222-2222-2222-222222222222","email":"someone-else@example.test","has_claude_max":true},
            "organization":{"uuid":"44444444-4444-4444-4444-444444444444","rate_limit_tier":"default_claude_max_20x"}});
        let rotated = json!({"access_token":"rotated-token","refresh_token":"rotated-refresh","expires_in":3600});
        let (origin, worker) = server_with(vec![
            ("200 OK", rotated.to_string()),
            ("200 OK", profile.to_string()),
            ("200 OK", usage.to_string()),
        ]);
        crate::claude_usage::http::TEST_ORIGIN.with(|o| *o.borrow_mut() = Some(origin));
        let home = dir.path().to_string_lossy().to_string();
        let inventory =
            run(&json!({"version":1,"action":"inventory","provider":"claude","homeDir":home}))
                .unwrap();
        let wanted = inventory["candidates"][0].clone();
        let out = run(&json!({"version":1,"action":"collect","provider":"claude","homeDir":home,"candidate":wanted})).unwrap();
        crate::claude_usage::http::TEST_ORIGIN.with(|o| *o.borrow_mut() = None);
        let _ = worker.join().unwrap();
        assert_eq!(out["failureCode"], "identity_mismatch", "{out}");
        assert!(out.get("sample").is_none_or(|s| s.is_null()), "{out}");
    }

    #[test]
    fn own_login_without_refresh_token_is_not_a_source() {
        let dir = live_fixture();
        let root = dir.path().join(".ccs/claude-own-logins/gmail");
        write(
            &root.join(".claude.json"),
            json!({"oauthAccount":{"accountUuid":"22222222-2222-2222-2222-222222222222",
                "organizationUuid":"44444444-4444-4444-4444-444444444444","emailAddress":"own@example.test"}}),
        );
        write(
            &root.join(".credentials.json"),
            json!({"claudeAiOauth":{"accessToken":"own-token","expiresAt":9000000000000_i64}}),
        );
        let ctx = Context {
            provider: "claude".into(),
            platform: "ubuntu",
            home: dir.path().to_owned(),
            ccs: dir.path().join(".ccs"),
            claude_profile: None,
        };
        let out = proof::scope(|| inventory(&ctx));
        let own: Vec<_> = out["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| {
                c["selectors"]
                    .as_array()
                    .is_some_and(|ss| ss.iter().any(|v| v.as_str() == Some("aac-own-login:gmail")))
            })
            .collect();
        assert!(
            own.is_empty(),
            "a folder without both tokens is never a source: {out}"
        );
        assert!(
            out["candidates"]
                .as_array()
                .unwrap()
                .iter()
                .all(|c| c.get("_refresh").is_none()),
            "the dead _refresh field is gone: {out}"
        );
    }

    #[test]
    fn a_long_named_own_login_is_listed_as_a_source() {
        let dir = live_fixture();
        let now = crate::claude_usage::now_ms();
        let name = "a".repeat(66);
        own_login_fixture(dir.path(), &name, now + 3_600_000);
        let ctx = Context {
            provider: "claude".into(),
            platform: "ubuntu",
            home: dir.path().to_owned(),
            ccs: dir.path().join(".ccs"),
            claude_profile: None,
        };
        let out = proof::scope(|| inventory(&ctx));
        let wanted = format!("aac-own-login:{name}");
        assert!(
            out["candidates"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["selectors"]
                    .as_array()
                    .is_some_and(|ss| ss.iter().any(|v| v.as_str() == Some(wanted.as_str())))),
            "a name over 64 characters is read, not just installed: {out}"
        );
    }

    #[test]
    fn an_unreadable_own_store_listing_reports_incomplete() {
        let dir = live_fixture();
        let store = dir.path().join(".ccs/claude-own-logins");
        for index in 0..257 {
            std::fs::create_dir_all(store.join(format!("acct{index}"))).expect("dir");
        }
        let ctx = Context {
            provider: "claude".into(),
            platform: "ubuntu",
            home: dir.path().to_owned(),
            ccs: dir.path().join(".ccs"),
            claude_profile: None,
        };
        let out = proof::scope(|| inventory(&ctx));
        assert!(
            out["incompleteSelectors"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v.as_str() == Some("aac-own-login:*")),
            "an overflowing own listing is incomplete, never silently empty: {out}"
        );
    }

    #[test]
    fn token_endpoint_429_is_rate_limited_not_sign_in_needed() {
        let dir = live_fixture();
        let now = crate::claude_usage::now_ms();
        own_login_fixture(dir.path(), "gmail", now + 60_000);
        let (origin, worker) = server_with(vec![(
            "429 Too Many Requests",
            "{\"error\":{\"type\":\"rate_limit_error\"}}".to_owned(),
        )]);
        crate::claude_usage::http::TEST_ORIGIN.with(|o| *o.borrow_mut() = Some(origin));
        let home = dir.path().to_string_lossy().to_string();
        let inventory =
            run(&json!({"version":1,"action":"inventory","provider":"claude","homeDir":home}))
                .unwrap();
        let wanted = inventory["candidates"][0].clone();
        let out = run(&json!({"version":1,"action":"collect","provider":"claude","homeDir":home,"candidate":wanted})).unwrap();
        crate::claude_usage::http::TEST_ORIGIN.with(|o| *o.borrow_mut() = None);
        let requests = worker.join().unwrap();
        assert_eq!(out["failureCode"], "rate_limited", "{out}");
        assert_eq!(requests.len(), 1, "{requests:?}");
    }

    #[test]
    fn token_endpoint_unreachable_is_unavailable_not_sign_in_needed() {
        let dir = live_fixture();
        let now = crate::claude_usage::now_ms();
        own_login_fixture(dir.path(), "gmail", now + 60_000);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        crate::claude_usage::http::TEST_ORIGIN
            .with(|o| *o.borrow_mut() = Some(format!("http://127.0.0.1:{port}")));
        let home = dir.path().to_string_lossy().to_string();
        let inventory =
            run(&json!({"version":1,"action":"inventory","provider":"claude","homeDir":home}))
                .unwrap();
        let wanted = inventory["candidates"][0].clone();
        let out = run(&json!({"version":1,"action":"collect","provider":"claude","homeDir":home,"candidate":wanted})).unwrap();
        crate::claude_usage::http::TEST_ORIGIN.with(|o| *o.borrow_mut() = None);
        assert_eq!(out["failureCode"], "unavailable", "{out}");
    }

    #[tokio::test]
    async fn cli_mode_candidate_with_own_storage_makes_no_token_post() {
        let dir = live_fixture();
        let now = crate::claude_usage::now_ms();
        own_login_fixture(dir.path(), "gmail", now + 60_000);
        let (origin, worker) = server_with(vec![(
            "200 OK",
            "{\"access_token\":\"rotated\",\"refresh_token\":\"rotated-refresh\",\"expires_in\":3600}".to_owned(),
        )]);
        crate::claude_usage::http::TEST_ORIGIN.with(|o| *o.borrow_mut() = Some(origin));
        let storage = dir
            .path()
            .join(".ccs/claude-own-logins/gmail/.credentials.json");
        let candidate = json!({
            "_mode": "cli",
            "_token": "stored-access",
            "_expires": now,
            "_own_storage": storage.to_string_lossy(),
            "email": "own@example.test"
        });
        let context = crate::failover::dispatch::Context {
            provider: "claude".into(),
            platform: "linux",
            home: dir.path().to_path_buf(),
            ccs: dir.path().join(".ccs"),
            claude_profile: None,
        };
        let out = super::collect(&candidate, &context).await;
        crate::claude_usage::http::TEST_ORIGIN.with(|o| *o.borrow_mut() = None);
        let requests = worker.join().unwrap();
        assert_eq!(out["failureCode"], "needs_sign_in", "{out}");
        assert!(
            requests.is_empty(),
            "refresh is keyed on mode, never on storage: {requests:?}"
        );
    }

    #[test]
    fn live_cli_login_near_expiry_makes_no_token_post() {
        let dir = fixture();
        let now = crate::claude_usage::now_ms();
        write(
            &dir.path().join(".claude/.credentials.json"),
            json!({"claudeAiOauth":{"accessToken":"live-token","refreshToken":"live-refresh",
                "expiresAt":now + 120_000,"subscriptionType":"pro"}}),
        );
        let creds = dir.path().join(".claude/.credentials.json");
        let before = std::fs::read(&creds).unwrap();
        let usage = json!({"five_hour":{"utilization":12,"resets_at":"2026-11-26T20:00:00Z"},
            "cedar_ember":{"eligible":true,"grants":[]},
            "juniper_tide":{"eligible":false,"available":false,"resets_per_week":0,"next_available_at":null}});
        let profile = json!({"account":{"uuid":"11111111-1111-1111-1111-111111111111","email":"user@example.test","has_claude_max":true},
            "organization":{"uuid":"33333333-3333-3333-3333-333333333333","rate_limit_tier":"default_claude_max_20x"}});
        let prepaid = json!({"amount":2500,"currency":"USD","next_expires_at":null});
        let (origin, worker) = server_with(vec![
            ("200 OK", profile.to_string()),
            ("200 OK", usage.to_string()),
            ("200 OK", prepaid.to_string()),
        ]);
        crate::claude_usage::http::TEST_ORIGIN.with(|o| *o.borrow_mut() = Some(origin));
        let home = dir.path().to_string_lossy().to_string();
        let inventory =
            run(&json!({"version":1,"action":"inventory","provider":"claude","homeDir":home}))
                .unwrap();
        let wanted = inventory["candidates"][0].clone();
        let out = run(&json!({"version":1,"action":"collect","provider":"claude","homeDir":home,"candidate":wanted})).unwrap();
        crate::claude_usage::http::TEST_ORIGIN.with(|o| *o.borrow_mut() = None);
        let requests = worker.join().unwrap();
        assert_eq!(out["failureCode"], Value::Null, "{out}");
        assert!(
            requests.iter().all(|r| r.starts_with("GET ")),
            "refresh is never applied to a live-session login: {requests:?}"
        );
        assert_eq!(std::fs::read(&creds).unwrap(), before);
    }

    #[test]
    fn mac_store_listing_ignores_unrelated_entries_and_finds_claude_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let store = home.join("Library/Application Support");
        discovery_fixture_markers(&store.join("Claude-work"));
        for i in 0..70 {
            std::fs::create_dir_all(store.join(format!("SomeApp{i}"))).unwrap();
        }
        std::fs::create_dir_all(store.join("Caf\u{e9}")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(store.join("SomeApp0"), store.join("OtherLink")).unwrap();
        let ctx = Context {
            provider: "claude".into(),
            platform: "mac",
            home: home.to_path_buf(),
            ccs: home.join(".ccs"),
            claude_profile: None,
        };
        let out = proof::scope(|| inventory_with(&ctx, true, discovery_fixture_cache));
        let selectors: Vec<String> = out["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|c| c["selectors"].as_array().into_iter().flatten())
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        assert!(
            selectors.iter().any(|v| v == "claude-desktop-profile:work"),
            "Claude-work found despite 70 unrelated dirs, a non-ASCII name and a symlink: {out}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn mac_desktop_discovery_reads_application_support_roots_and_mac_launchers() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        discovery_fixture_markers(&home.join("Library/Application Support/Claude"));
        discovery_fixture_markers(&home.join("Library/Application Support/Claude-work"));
        write(
            &home.join(".ccs/claude-desktop-profiles.json"),
            json!({"version":1,"profiles":[
                {"id":"livia","email":"livia@example.test",
                 "mac":{"launcherName":"Claude","isDefault":false,
                        "profilePath":home.join("Library/Application Support/Claude-livia").to_string_lossy()}},
                {"id":"winonly","email":"winonly@example.test",
                 "windows":{"launcherName":"Claude","isDefault":true,
                            "profilePath":"C:\\Users\\x\\AppData\\Roaming\\Claude"}}
            ]}),
        );
        discovery_fixture_markers(&home.join("Library/Application Support/Claude-livia"));
        let ctx = Context {
            provider: "claude".into(),
            platform: "mac",
            home: home.to_path_buf(),
            ccs: home.join(".ccs"),
            claude_profile: None,
        };
        let out = proof::scope(|| inventory_with(&ctx, true, discovery_fixture_cache));
        let mut selectors: Vec<&str> = out["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|c| {
                c["selectors"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(Value::as_str)
            })
            .collect();
        selectors.sort();
        selectors.dedup();
        for expected in [
            "claude-desktop-profile:default",
            "claude-desktop-profile:work",
            "claude-desktop-profile:livia",
        ] {
            assert!(
                selectors.contains(&expected),
                "missing {expected} in {selectors:?}: {out}"
            );
        }
        assert!(
            !selectors.contains(&"claude-desktop-profile:winonly"),
            "a windows-only launcher produces no mac desktop candidate: {out}"
        );
        let livia = out["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| {
                c["selectors"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|s| s == "claude-desktop-profile:livia")
            })
            .unwrap_or_else(|| panic!("no livia candidate: {out}"));
        assert_eq!(livia["email"], "livia@example.test", "{out}");
    }

    #[cfg(unix)]
    #[test]
    fn mac_desktop_discovery_marks_an_undecryptable_cache_incomplete() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        discovery_fixture_markers(&home.join("Library/Application Support/Claude"));
        let ctx = Context {
            provider: "claude".into(),
            platform: "mac",
            home: home.to_path_buf(),
            ccs: home.join(".ccs"),
            claude_profile: None,
        };
        let failing: DesktopDecrypt =
            |_: &Path| Err(crate::claude_usage::Unavailable::new("unavailable"));
        let out = proof::scope(|| inventory_with(&ctx, true, failing));
        assert_eq!(out["candidates"], json!([]), "{out}");
        assert_eq!(
            out["incompleteSelectors"],
            json!([
                "claude-desktop-profile:default",
                "claude-profile:default",
                "discover"
            ]),
            "{out}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn r3neon_h4c_fault_invalid_grant_refresh_updates_own_health_row() {
        let dir = live_fixture();
        let now = crate::claude_usage::now_ms();
        own_login_fixture(dir.path(), "gmail", now + 60_000);
        let creds = dir
            .path()
            .join(".ccs/claude-own-logins/gmail/.credentials.json");
        let mut doc: Value = serde_json::from_slice(&std::fs::read(&creds).unwrap()).unwrap();
        doc["claudeAiOauth"]["refreshTokenExpiresAt"] = json!(now + 86_400_000);
        std::fs::write(&creds, serde_json::to_vec(&doc).unwrap()).unwrap();
        let before_bytes = std::fs::read(&creds).unwrap();
        let (origin, worker) = server_with(vec![(
            "400 Bad Request",
            r#"{"error":"invalid_grant"}"#.to_owned(),
        )]);
        crate::claude_usage::http::TEST_ORIGIN.with(|o| *o.borrow_mut() = Some(origin));
        let home = dir.path().to_string_lossy().to_string();
        let inv =
            run(&json!({"version":1,"action":"inventory","provider":"claude","homeDir":home}))
                .unwrap();
        let wanted = inv["candidates"][0].clone();
        let out = run(&json!({"version":1,"action":"collect","provider":"claude","homeDir":home,"candidate":wanted})).unwrap();
        crate::claude_usage::http::TEST_ORIGIN.with(|o| *o.borrow_mut() = None);
        let _ = worker.join().unwrap();
        assert_eq!(out["failureCode"], "needs_sign_in", "{out}");
        assert_eq!(std::fs::read(&creds).unwrap(), before_bytes);
        let health = crate::signin::run(&json!({"home": home, "nowMs": now})).unwrap();
        let own = &health["aacOwnLogins"][0];
        assert_eq!(
            own["state"], "needs_sign_in",
            "R3-H4c: after invalid_grant refresh, own health row stayed signed_in: {health}"
        );
    }

    #[test]
    fn r3neon_h4c_neighbor_503_refresh_keeps_own_health_row_not_signed_out() {
        let dir = live_fixture();
        let now = crate::claude_usage::now_ms();
        own_login_fixture(dir.path(), "gmail", now + 60_000);
        let creds = dir
            .path()
            .join(".ccs/claude-own-logins/gmail/.credentials.json");
        let mut doc: Value = serde_json::from_slice(&std::fs::read(&creds).unwrap()).unwrap();
        doc["claudeAiOauth"]["refreshTokenExpiresAt"] = json!(now + 86_400_000);
        std::fs::write(&creds, serde_json::to_vec(&doc).unwrap()).unwrap();
        let (origin, worker) = server_with(vec![("503 Service Unavailable", "{}".to_owned())]);
        crate::claude_usage::http::TEST_ORIGIN.with(|o| *o.borrow_mut() = Some(origin));
        let home = dir.path().to_string_lossy().to_string();
        let inv =
            run(&json!({"version":1,"action":"inventory","provider":"claude","homeDir":home}))
                .unwrap();
        let wanted = inv["candidates"][0].clone();
        let out = run(&json!({"version":1,"action":"collect","provider":"claude","homeDir":home,"candidate":wanted})).unwrap();
        crate::claude_usage::http::TEST_ORIGIN.with(|o| *o.borrow_mut() = None);
        let _ = worker.join().unwrap();
        assert_eq!(out["failureCode"], "unavailable", "{out}");
        let health = crate::signin::run(&json!({"home": home, "nowMs": now})).unwrap();
        assert_eq!(health["aacOwnLogins"][0]["state"], "signed_in", "{health}");
    }

    #[test]
    fn r3neon_m3_fault_non_ascii_own_store_reports_incomplete_without_poisoning_inventory() {
        let dir = live_fixture();
        let store = dir.path().join(".ccs/claude-own-logins");
        std::fs::create_dir_all(store.join("caf\u{e9}")).unwrap();
        let ctx = Context {
            provider: "claude".into(),
            platform: "ubuntu",
            home: dir.path().to_owned(),
            ccs: dir.path().join(".ccs"),
            claude_profile: None,
        };
        let out = proof::scope(|| inventory(&ctx));
        assert_ne!(
            out,
            proof::fallback(),
            "R3-M3: non-ASCII in own store poisoned whole inventory: {out}"
        );
        let incomplete = out["incompleteSelectors"]
            .as_array()
            .expect("incompleteSelectors present");
        assert!(
            incomplete
                .iter()
                .any(|v| v.as_str() == Some("aac-own-login:*")),
            "R3-M3: expected aac-own-login:* in incompleteSelectors: {out}"
        );
        assert!(
            !out["candidates"].as_array().unwrap().is_empty(),
            "R3-M3: live ~/.claude candidate must survive own store incomplete: {out}"
        );
    }

    #[test]
    fn r3neon_m3_neighbor_valid_long_own_folder_installs_and_reads() {
        let dir = live_fixture();
        let now = crate::claude_usage::now_ms();
        let name = "b".repeat(68);
        let staging = format!(".staging-{name}");
        let store = dir.path().join(".ccs/claude-own-logins");
        let sdir = store.join(&staging);
        write(
            &sdir.join(".claude.json"),
            json!({"oauthAccount":{"accountUuid":"22222222-2222-2222-2222-222222222222","organizationUuid":"44444444-4444-4444-4444-444444444444","emailAddress":"long@example.test"}}),
        );
        write(
            &sdir.join(".credentials.json"),
            json!({"claudeAiOauth":{"accessToken":"tok","refreshToken":"ref","expiresAt":now+3_600_000,"scopes":["user:profile"]}}),
        );
        let inst = crate::signin::own_install(
            &json!({"ccsDir": dir.path().join(".ccs"), "name": name, "staging": staging, "expectedEmail": "long@example.test"}),
        );
        assert_eq!(inst["email"], "long@example.test", "{inst}");
        let inv = run(
            &json!({"version":1,"action":"inventory","provider":"claude","homeDir": dir.path()}),
        )
        .unwrap();
        let wanted = format!("aac-own-login:{name}");
        assert!(
            inv["candidates"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["selectors"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|s| s == &wanted)),
            "{inv}"
        );
    }

    #[test]
    fn r3neon_l1_fault_inventory_respects_ccs_dir_like_own_install() {
        if std::env::var("AAC_L1_CHILD").is_err() {
            let dir = tempfile::tempdir().unwrap();
            let home = dir.path().join("home");
            let custom_ccs = dir.path().join("custom-ccs");
            std::fs::create_dir_all(&home).unwrap();
            std::fs::create_dir_all(&custom_ccs).unwrap();
            let exe = std::env::current_exe().unwrap();
            let out = std::process::Command::new(exe)
                .args([
                    "--exact",
                    "failover::claude::tests::r3neon_l1_fault_inventory_respects_ccs_dir_like_own_install",
                    "--nocapture",
                ])
                .env("AAC_L1_CHILD", "1")
                .env("HOME", &home)
                .env("USERPROFILE", &home)
                .env("CCS_DIR", &custom_ccs)
                .env_remove("CCS_HOME")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "R3-L1 child failed:\n{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            return;
        }
        let custom_ccs = PathBuf::from(std::env::var_os("CCS_DIR").unwrap());
        let now = crate::claude_usage::now_ms();
        let sdir = custom_ccs.join("claude-own-logins/.staging-gmail");
        write(
            &sdir.join(".claude.json"),
            json!({"oauthAccount":{"accountUuid":"22222222-2222-2222-2222-222222222222","organizationUuid":"44444444-4444-4444-4444-444444444444","emailAddress":"own@example.test"}}),
        );
        write(
            &sdir.join(".credentials.json"),
            json!({"claudeAiOauth":{"accessToken":"tok","refreshToken":"ref","expiresAt":now+3_600_000,"scopes":["user:profile"]}}),
        );
        let inst = crate::signin::own_install(
            &json!({"name": "gmail", "staging": ".staging-gmail", "expectedEmail": "own@example.test"}),
        );
        assert_eq!(inst["email"], "own@example.test", "{inst}");
        let inv = run(&json!({"version":1,"action":"inventory","provider":"claude"})).unwrap();
        assert!(
            inv["candidates"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["selectors"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|s| s == "aac-own-login:gmail")),
            "R3-L1: failover-inventory ignored CCS_DIR while own_install used it! inv={inv}"
        );
    }

    #[test]
    fn r3neon_l1_neighbor_inventory_reads_default_home_ccs() {
        if std::env::var("AAC_L1N_CHILD").is_err() {
            let dir = tempfile::tempdir().unwrap();
            let home = dir.path().join("home");
            std::fs::create_dir_all(&home).unwrap();
            let exe = std::env::current_exe().unwrap();
            let out = std::process::Command::new(exe)
                .args([
                    "--exact",
                    "failover::claude::tests::r3neon_l1_neighbor_inventory_reads_default_home_ccs",
                    "--nocapture",
                ])
                .env("AAC_L1N_CHILD", "1")
                .env("HOME", &home)
                .env("USERPROFILE", &home)
                .env_remove("CCS_DIR")
                .env_remove("CCS_HOME")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "R3-L1 neighbor child failed:\n{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            return;
        }
        let home = PathBuf::from(
            std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap(),
        );
        let now = crate::claude_usage::now_ms();
        let sdir = home.join(".ccs/claude-own-logins/.staging-gmail");
        write(
            &sdir.join(".claude.json"),
            json!({"oauthAccount":{"accountUuid":"22222222-2222-2222-2222-222222222222","organizationUuid":"44444444-4444-4444-4444-444444444444","emailAddress":"own@example.test"}}),
        );
        write(
            &sdir.join(".credentials.json"),
            json!({"claudeAiOauth":{"accessToken":"tok","refreshToken":"ref","expiresAt":now+3_600_000,"scopes":["user:profile"]}}),
        );
        let inst = crate::signin::own_install(
            &json!({"name": "gmail", "staging": ".staging-gmail", "expectedEmail": "own@example.test"}),
        );
        assert_eq!(inst["email"], "own@example.test", "{inst}");
        let inv = run(&json!({"version":1,"action":"inventory","provider":"claude"})).unwrap();
        assert!(
            inv["candidates"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["selectors"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|s| s == "aac-own-login:gmail")),
            "{inv}"
        );
    }
}
