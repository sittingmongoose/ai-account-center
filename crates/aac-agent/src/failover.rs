mod claude;
mod console;
mod core;

pub(crate) use claude::DesktopDecrypt;

pub(crate) fn unreadable_desktop_profiles(
    home: &Path,
    ccs: &Path,
    decrypt: claude::DesktopDecrypt,
) -> Vec<(String, String)> {
    claude::unreadable_desktop_profiles(home, ccs, decrypt)
}
pub(crate) mod dispatch;
use crate::{codex_renew, files, proof};
use aac_core::Failure;
use aac_files::read::{Ancestors, Mode, Owner, ReadPolicy};
use base64::Engine;
pub(crate) use dispatch::{Adapter, Context};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

const CORE_CAP: usize = 1_048_576;

fn matches(pattern: &str, value: &str) -> bool {
    regex::Regex::new(pattern).is_ok_and(|re| re.is_match(value))
}
fn missing(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
    )
}
fn metadata(path: &Path) -> Option<fs::Metadata> {
    metadata_below(root_of(path), path)
}
fn metadata_below(base: &Path, path: &Path) -> Option<fs::Metadata> {
    if files::linked_within(base, path) {
        proof::reject();
        return None;
    }
    match fs::symlink_metadata(path) {
        Ok(m) => Some(m),
        Err(e) if missing(&e) => None,
        Err(_) => {
            proof::reject();
            None
        }
    }
}
fn root_of(path: &Path) -> &Path {
    path.ancestors().last().unwrap_or(path)
}
fn document(bytes: &[u8], cap: usize, bom: bool) -> Option<Value> {
    let value = proof::json(bytes, cap, bom)?;
    let raw = if bom {
        bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)
    } else {
        bytes
    };
    let mut compact = Vec::new();
    let (mut quoted, mut escaped) = (false, false);
    for &byte in raw {
        if quoted {
            compact.push(byte);
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                quoted = false;
            }
        } else if byte == b'"' {
            quoted = true;
            compact.push(byte);
        } else if !matches!(byte, b' ' | b'\t' | b'\n' | b'\r') {
            compact.push(byte);
        }
    }
    if serde_json::to_vec(&value).is_ok_and(|b| b == compact) {
        Some(value)
    } else {
        proof::reject();
        None
    }
}
pub(crate) fn request_proven(bytes: &[u8]) -> bool {
    bytes.len() <= 64 * 1024 && document(bytes, 64 * 1024, false).is_some()
}
const UNPROVEN: &str = "request-not-proven";
pub(crate) fn unproven_args(args: &Value) -> Value {
    let action = args["action"]
        .as_str()
        .filter(|a| ["inventory", "collect"].contains(a));
    json!({"unprovenRawRequest": true, "action": action})
}
fn unproven(args: &Value) -> Value {
    if args["action"] == "collect" {
        let mut out = dispatch::failure("unavailable", &Value::Null, &Value::Null);
        out["reason"] = json!(UNPROVEN);
        out
    } else {
        json!({"version":1,"action":"inventory","candidates":[],"failed":true,"reason":UNPROVEN})
    }
}
fn read(path: &Path, cap: usize, bom: bool) -> Option<Value> {
    read_with_policy(path, cap, bom, false)
}
fn present(path: &Path, cap: usize, private: bool) -> Option<Vec<u8>> {
    let policy = ReadPolicy::capped(cap as u64)
        .ancestors(Ancestors::NoLinkBelow(root_of(path)))
        .owner(Owner::Mine)
        .mode(if private { Mode::Private } else { Mode::Any });
    match files::read_with(path, &policy) {
        files::Regular::Read(bytes, _) => Some(bytes),
        files::Regular::Missing => None,
        _ => {
            proof::reject();
            None
        }
    }
}
fn foreign(path: &Path, cap: usize) -> Option<Value> {
    object(&present(path, cap, false)?, cap)
}
fn object(bytes: &[u8], cap: usize) -> Option<Value> {
    let value = proof::lenient_json(bytes, cap, true)?;
    if value.is_object() {
        Some(value)
    } else {
        proof::reject();
        None
    }
}
fn claude_metadata(path: &Path) -> Value {
    let Some(Value::Object(mut document)) = foreign(path, CORE_CAP) else {
        return Value::Null;
    };
    let account = document.remove("oauthAccount").unwrap_or(Value::Null);
    let field = |name: &str| account.get(name).filter(|v| v.is_string()).cloned();
    let mut kept = serde_json::Map::new();
    for name in ["accountUuid", "organizationUuid", "emailAddress"] {
        if let Some(value) = field(name) {
            kept.insert(name.into(), value);
        }
    }
    json!({"oauthAccount": kept})
}
fn read_with_policy(path: &Path, cap: usize, bom: bool, private: bool) -> Option<Value> {
    let bytes = present(path, cap, private)?;
    let value = document(&bytes, cap, bom)?;
    if !value.is_object() {
        proof::reject();
        return None;
    }
    Some(value)
}
fn children(path: &Path, dirs_only: bool, cap: usize) -> Vec<PathBuf> {
    children_below(root_of(path), path, dirs_only, cap)
}
fn children_below(base: &Path, path: &Path, dirs_only: bool, cap: usize) -> Vec<PathBuf> {
    let Some(info) = metadata_below(base, path) else {
        return vec![];
    };
    if !info.is_dir() {
        proof::reject();
        return vec![];
    }
    let Ok(iter) = aac_files::read::entries(path, cap) else {
        proof::reject();
        return vec![];
    };
    let mut result = Vec::new();
    for entry in iter {
        let Ok(entry) = entry else {
            proof::reject();
            return vec![];
        };
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            proof::reject();
            return vec![];
        };
        if !proof::ascii(&name) {
            return vec![];
        }
        result.push(entry.path());
    }
    result.sort();
    if dirs_only {
        result.retain(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            files::safe_name(name) && metadata_below(base, p).is_some_and(|m| m.is_dir())
        });
        if result.len() > 64 {
            proof::reject();
            result.clear();
        }
    }
    result
}
fn canonical(value: &Value) -> Value {
    match value {
        Value::Object(obj) => {
            let sorted: BTreeMap<_, _> =
                obj.iter().map(|(k, v)| (k.clone(), canonical(v))).collect();
            serde_json::to_value(sorted).unwrap_or(Value::Null)
        }
        Value::Array(items) => Value::Array(items.iter().map(canonical).collect()),
        _ => value.clone(),
    }
}
fn digest(value: &Value) -> String {
    aac_core::sha256_hex(serde_json::to_vec(&canonical(value)).unwrap_or_default())
}
fn desktop_text(value: &Value, cap: usize) -> Option<String> {
    let raw = value.as_str()?;
    if raw.len() > cap {
        return None;
    }
    let text = proof::strip(raw);
    if text.is_empty()
        || text.bytes().any(|c| c < 32 || c == 127)
        || matches(
            r"(?i)(bearer[\t\n\x0b\x0c\r ]|dca:|sk-[A-Za-z0-9]|eyJ[A-Za-z0-9_-]{8})",
            text,
        )
    {
        return None;
    }
    Some(text.into())
}
fn public_text(value: &Value, cap: usize) -> Option<String> {
    let raw = value.as_str()?;
    if raw.len() > cap
        || raw.bytes().any(|c| c < 32 || c == 127)
        || matches(
            r"(?i)(bearer[\t\n\x0b\x0c\r ]|sk[-_]|dca:|eyJ[A-Za-z0-9_-]{8}|access_token|refresh_token|https?://)",
            raw,
        )
    {
        return None;
    }
    let text = proof::strip(raw);
    (!text.is_empty()).then(|| text.into())
}
fn email(value: &Value, public: bool) -> Option<String> {
    let text = if public {
        public_text(value, 254)
    } else {
        desktop_text(value, 254)
    }?;
    matches(
        r"\A[^\t\n\x0b\x0c\r @]+@[^\t\n\x0b\x0c\r @]+\.[^\t\n\x0b\x0c\r @]+\z",
        &text,
    )
    .then_some(text)
}
fn secret(value: &Value) -> Option<&str> {
    let raw = value.as_str()?;
    if raw.len() > 16384 {
        return None;
    }
    let text = proof::strip(raw);
    (!text.is_empty() && text.bytes().all(|c| c > 32 && c != 127)).then_some(text)
}
fn id(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 512 && s.bytes().all(|c| c > 32 && c != 127))
}
fn uuid(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|s| {
            matches(
                r"\A[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\z",
                s,
            )
        })
        .map(str::to_ascii_lowercase)
}
fn jwt(value: &Value) -> Value {
    let Some(text) = value.as_str().filter(|s| s.len() <= 32768) else {
        return json!({});
    };
    let parts: Vec<_> = text.split('.').collect();
    if parts.len() != 3
        || parts.iter().any(|p| {
            p.is_empty()
                || p.len() % 4 == 1
                || !p
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
        })
    {
        return json!({});
    }
    let mut decoded = Vec::new();
    for part in &parts[..2] {
        let Ok(bytes) = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(part) else {
            proof::reject();
            return json!({});
        };
        let Some(value) = proof::lenient_json(&bytes, CORE_CAP, false) else {
            return json!({});
        };
        if !value.is_object() {
            return json!({});
        }
        decoded.push(value);
    }
    decoded.pop().unwrap_or_else(|| json!({}))
}
struct T3Instance {
    name: String,
    homes: Vec<PathBuf>,
}

fn t3_settings_roots(home: &Path, ccs: &Path, provider: &str) -> Vec<PathBuf> {
    t3_instances(home, ccs, provider)
        .into_iter()
        .flat_map(|instance| instance.homes)
        .collect()
}

fn t3_instances(home: &Path, ccs: &Path, provider: &str) -> Vec<T3Instance> {
    let mut t3 = Vec::new();
    let settings =
        foreign(&home.join(".t3/userdata/settings.json"), CORE_CAP).unwrap_or(Value::Null);
    if let Some(instances) = settings.get("providerInstances").filter(|v| !v.is_null()) {
        if let Some(instances) = instances.as_object() {
            if instances.len() > 64 {
                proof::reject();
            }
            for (id, item) in instances.iter().take(64) {
                if item.is_null() {
                    continue;
                }
                if !item.is_object() {
                    proof::reject();
                    continue;
                }
                if item["driver"]
                    != (if provider == "codex" {
                        "codex"
                    } else {
                        "claudeAgent"
                    })
                {
                    continue;
                }
                if item
                    .get("config")
                    .is_some_and(|v| !v.is_null() && !v.is_object())
                {
                    proof::reject();
                    continue;
                }
                let mut homes = Vec::new();
                for field in if provider == "codex" {
                    &["homePath", "shadowHomePath"][..]
                } else {
                    &["homePath"][..]
                } {
                    let value = &item["config"][field];
                    if value.is_null() {
                        continue;
                    }
                    let Some(raw) = value
                        .as_str()
                        .filter(|s| s.len() <= 1024 && !s.contains('\0'))
                    else {
                        proof::reject();
                        continue;
                    };
                    let text = proof::strip(raw);
                    if text.is_empty() {
                        continue;
                    }
                    if files::double_root(text) {
                        continue;
                    }
                    let path = if text == "~" {
                        home.to_path_buf()
                    } else if text.starts_with("~/") || text.starts_with("~\\") {
                        home.join(&text[2..])
                    } else {
                        PathBuf::from(text)
                    };
                    let path = files::lexical(&path);
                    if path.is_absolute() && (path.starts_with(home) || path.starts_with(ccs)) {
                        homes.push(path);
                    } else {
                        proof::reject();
                    }
                }
                t3.push(T3Instance {
                    name: item["displayName"].as_str().unwrap_or(id).to_owned(),
                    homes,
                });
            }
        } else {
            proof::reject();
        }
    }
    t3
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum HomeRank {
    InstanceLogin,
    DefaultHome,
    UnusedT3Folder,
    Other,
}

fn default_home(home: &Path, provider: &str) -> PathBuf {
    home.join(if provider == "codex" {
        ".codex"
    } else {
        ".claude"
    })
}

fn home_of_instance(home: &Path, provider: &str, instance: &T3Instance) -> PathBuf {
    instance
        .homes
        .last()
        .cloned()
        .unwrap_or_else(|| default_home(home, provider))
}

struct Roots {
    listed: Vec<(PathBuf, Vec<String>)>,
    instance_login_homes: BTreeSet<PathBuf>,
    an_instance_writes_the_default_home: bool,
    default_home_path: PathBuf,
    unused_t3_folders: BTreeSet<PathBuf>,
}

impl Roots {
    fn rank(&self, root: &Path) -> HomeRank {
        if self.instance_login_homes.contains(root) {
            HomeRank::InstanceLogin
        } else if self.an_instance_writes_the_default_home && root == self.default_home_path {
            HomeRank::DefaultHome
        } else if self.unused_t3_folders.contains(root) {
            HomeRank::UnusedT3Folder
        } else {
            HomeRank::Other
        }
    }
}

fn roots(home: &Path, ccs: &Path, provider: &str) -> Roots {
    let mut result = vec![(
        default_home(home, provider),
        vec!["discover".into(), format!("{provider}-profile:default")],
    )];
    for root in children(
        &ccs.join(if provider == "codex" {
            "codex-instances"
        } else {
            "instances"
        }),
        true,
        1024,
    ) {
        let name = root.file_name().unwrap_or_default().to_string_lossy();
        result.push((root.clone(), vec![format!("{provider}-profile:{name}")]));
    }
    let mut t3 = children(
        &home.join(if provider == "codex" {
            ".codex-t3"
        } else {
            ".claude-t3"
        }),
        true,
        1024,
    );
    if provider == "codex" {
        t3.extend(
            children(&home.join(".t3/userdata/providers/codex"), true, 1024)
                .into_iter()
                .map(|p| p.join("shadow")),
        );
    }
    let mut unused_t3_folders: BTreeSet<PathBuf> = t3.iter().cloned().collect();
    let mut instance_login_homes = BTreeSet::new();
    let mut an_instance_writes_the_default_home = false;
    let default = default_home(home, provider);
    for instance in t3_instances(home, ccs, provider) {
        let written = home_of_instance(home, provider, &instance);
        if written == default {
            an_instance_writes_the_default_home = true;
        } else {
            instance_login_homes.insert(written);
        }
        for folder in &instance.homes {
            unused_t3_folders.remove(folder);
        }
        t3.extend(instance.homes);
    }
    result.extend(t3.into_iter().map(|p| (p, vec!["t3".into()])));
    if result.len() > 256 {
        proof::reject();
        result.truncate(256);
    }
    Roots {
        listed: result,
        instance_login_homes,
        an_instance_writes_the_default_home,
        default_home_path: default_home(home, provider),
        unused_t3_folders,
    }
}

struct ClaudeCode {
    rows: Vec<Value>,
    incomplete: Vec<String>,
    instance_listing_unread: bool,
}

fn claude_code_candidates(home: &Path, ccs: &Path, windows: bool) -> ClaudeCode {
    let mut out = ClaudeCode {
        rows: vec![],
        incomplete: vec![],
        instance_listing_unread: false,
    };
    let mut claude_roots: Vec<(PathBuf, Vec<String>)> = vec![(
        home.join(".claude"),
        vec!["discover".into(), "claude-profile:default".into()],
    )];
    let instances = ccs.join("instances");
    match proof::scope_opt(|| children(&instances, true, 1024)) {
        Some(dirs) => {
            for root in dirs {
                let name = root.file_name().unwrap_or_default().to_string_lossy();
                claude_roots.push((root.clone(), vec![format!("claude-profile:{name}")]));
            }
        }
        None => {
            out.instance_listing_unread = true;
            if windows
                && proof::scope_opt(|| {
                    metadata(&instances.join("default")).is_some_and(|m| m.is_dir())
                }) != Some(false)
            {
                out.incomplete.push("claude-profile:default".into());
            }
        }
    }
    match proof::scope_opt(|| children(&home.join(".claude-t3"), true, 1024)) {
        Some(dirs) => {
            claude_roots.extend(dirs.into_iter().map(|p| (p, vec!["t3".into()])));
        }
        None => out.incomplete.push("t3".into()),
    }
    match proof::scope_opt(|| t3_settings_roots(home, ccs, "claude")) {
        Some(t3) => {
            claude_roots.extend(t3.into_iter().map(|p| (p, vec!["t3".into()])));
        }
        None => out.incomplete.push("t3".into()),
    }
    if claude_roots.len() > 256 {
        for (_, selectors) in claude_roots.drain(256..) {
            out.incomplete.extend(selectors);
        }
    }
    for (root, selectors) in claude_roots {
        if !root.starts_with(home) && !root.starts_with(ccs) {
            out.incomplete.extend(selectors);
            continue;
        }
        let read_root = proof::scope_opt(|| {
            let metadata_path = if root == home.join(".claude") {
                home.join(".claude.json")
            } else {
                root.join(".claude.json")
            };
            let raw = claude_metadata(&metadata_path);
            let account = &raw["oauthAccount"];
            let (Some(account_id), Some(org_id), Some(address)) = (
                uuid(&account["accountUuid"]),
                uuid(&account["organizationUuid"]),
                email(&account["emailAddress"], false),
            ) else {
                return None;
            };
            let storage = root.join(".credentials.json");
            let credentials = foreign(&storage, CORE_CAP).unwrap_or(Value::Null);
            let oauth = &credentials["claudeAiOauth"];
            let access_token = secret(&oauth["accessToken"])?;
            let plan = desktop_text(&oauth["subscriptionType"], 64);
            let binding = json!([account_id, org_id]);
            let revision = json!([oauth, account_id, org_id, address]);
            Some(json!({
                "locator": digest(&json!(["claude", storage.to_string_lossy().replace('\\', "/")])),
                "selectors": selectors.clone(),
                "identity": {
                    "kind": "claude-account-org-v1",
                    "key": digest(&json!(["claude", binding]))
                },
                "revision": digest(&revision),
                "email": address,
                "plan": plan,
                "_token": access_token,
                "_account": account_id,
                "_organization": org_id,
                "_expires": oauth["expiresAt"]
                    .as_f64()
                    .filter(|n| n.is_finite())
                    .and(oauth.get("expiresAt").cloned()),
                "_mode": "cli"
            }))
        });
        match read_root {
            None => out.incomplete.extend(selectors),
            Some(None) => {}
            Some(Some(item)) => {
                if let Some(old) = out
                    .rows
                    .iter_mut()
                    .find(|v| v["locator"] == item["locator"])
                {
                    let mut merged: Vec<_> = old["selectors"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .chain(item["selectors"].as_array().into_iter().flatten())
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect();
                    merged.sort();
                    merged.dedup();
                    old["selectors"] = json!(merged);
                } else if out.rows.len() < 64 {
                    out.rows.push(item);
                }
            }
        }
    }
    out
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Damaged {
    Refuses,
    Skipped,
}

struct CodexPrincipal<'a> {
    binding: Value,
    account: String,
    email: String,
    plan: Option<String>,
    id_token: &'a str,
    access_token: &'a str,
}

fn codex_principal(raw: &Value) -> Option<CodexPrincipal<'_>> {
    let tokens = &raw["tokens"];
    let claims = jwt(&tokens["id_token"]);
    let auth = &claims["https://api.openai.com/auth"];
    let account = id(&auth["chatgpt_account_id"])?;
    let address_raw = if py_truth(&claims["email"]) {
        &claims["email"]
    } else {
        &claims["https://api.openai.com/profile"]["email"]
    };
    let address = email(address_raw, false)?;
    if !tokens["account_id"].is_null() && tokens["account_id"] != account {
        return None;
    }
    let fields = [
        &auth["chatgpt_user_id"],
        &auth["user_id"],
        &claims["sub"],
        &claims["iss"],
    ];
    if fields.iter().any(|v| !v.is_null() && id(v).is_none()) {
        return None;
    }
    if py_truth(fields[0]) && py_truth(fields[1]) && fields[0] != fields[1] {
        return None;
    }
    let user = if py_truth(fields[0]) {
        fields[0]
    } else {
        fields[1]
    };
    let binding = json!([
        account,
        user,
        claims["sub"],
        claims["iss"],
        if py_truth(user) || (py_truth(&claims["sub"]) && py_truth(&claims["iss"])) {
            Value::Null
        } else {
            json!(address)
        }
    ]);
    let access = jwt(&tokens["access_token"]);
    let access_auth = &access["https://api.openai.com/auth"];
    if [
        ("chatgpt_account_id", &auth["chatgpt_account_id"]),
        ("chatgpt_user_id", user),
        ("user_id", user),
    ]
    .iter()
    .any(|(key, expected)| {
        access_auth
            .get(key)
            .is_some_and(|v| py_truth(expected) && v != *expected)
    }) || [("sub", &claims["sub"]), ("iss", &claims["iss"])]
        .iter()
        .any(|(key, expected)| {
            access
                .get(key)
                .is_some_and(|v| py_truth(expected) && v != *expected)
        })
    {
        return None;
    }
    let access_token = secret(&tokens["access_token"])?;
    let id_token = tokens["id_token"].as_str()?;
    Some(CodexPrincipal {
        binding,
        account: account.to_owned(),
        email: address,
        plan: desktop_text(&auth["chatgpt_plan_type"], 64),
        id_token,
        access_token,
    })
}

fn identity_key(provider: &str, binding: &Value) -> String {
    digest(&json!([provider, binding]))
}

pub(crate) struct CodexLoginFile {
    pub identity: String,
    pub email: String,
    pub plan: Option<String>,
    pub renewable: bool,
}

pub(crate) fn codex_login_file(bytes: &[u8]) -> Option<CodexLoginFile> {
    let raw = proof::scope_opt(|| proof::lenient_json(bytes, CORE_CAP, true))??;
    let login = codex_principal(&raw)?;
    Some(CodexLoginFile {
        identity: identity_key("codex", &login.binding),
        email: login.email,
        plan: login.plan,
        renewable: secret(&raw["tokens"]["refresh_token"]).is_some(),
    })
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SignInHome {
    Found(PathBuf),
    Unknown,
    Unreadable,
}

pub(crate) fn codex_sign_in_home(
    home: &Path,
    ccs: &Path,
    identity: &str,
    address: &str,
    shares_the_address: bool,
) -> SignInHome {
    let Some(logins) = captured_logins(home, ccs, identity, Damaged::Skipped) else {
        return SignInHome::Unreadable;
    };
    let first = logins.into_iter().next();
    let in_an_instance_home = first
        .as_ref()
        .is_some_and(|first| first.rank == HomeRank::InstanceLogin);
    let first = first
        .and_then(|first| first.login)
        .map(|login| login.folder);
    if let (true, Some(folder)) = (in_an_instance_home, &first) {
        return SignInHome::Found(folder.clone());
    }
    let Some(signed_out) =
        proof::scope_opt(|| signed_out_t3_home(home, ccs, identity, address, shares_the_address))
    else {
        return SignInHome::Unreadable;
    };
    match (signed_out, first) {
        (Some(SignedOut::ItsOwnHome(folder)), _) | (_, Some(folder)) => SignInHome::Found(folder),
        (Some(SignedOut::OnlyALastResort(folder)), None) => SignInHome::Found(folder),
        (None, None) => SignInHome::Unknown,
    }
}

enum SignedOut {
    ItsOwnHome(PathBuf),
    OnlyALastResort(PathBuf),
}

struct AFreeHome {
    folder: PathBuf,
    named_for_the_account: bool,
    named_and_emptied: bool,
    unnamed_without_a_file: bool,
    remembers_the_account: bool,
    anothers: bool,
}

fn names_address(label: &str, address: &str) -> Option<bool> {
    let mut addresses = label
        .split(|c: char| c.is_whitespace() || "()<>[],;".contains(c))
        .filter(|word| word.contains('@'))
        .peekable();
    addresses.peek()?;
    Some(addresses.any(|held| held.eq_ignore_ascii_case(address)))
}

fn signed_out_t3_home(
    home: &Path,
    ccs: &Path,
    identity: &str,
    address: &str,
    shares_the_address: bool,
) -> Option<SignedOut> {
    let now = aac_core::UtcMs::now().ok().map(|clock| clock.get() as i64);
    let read = read_codex_homes(home, ccs, now)?;
    let seen = codex_renew::seen_homes(&home.join(".ccs"));
    let holds_a_login = read.iter().any(|read| {
        of_a_tool(&read.selectors)
            && matches!(&read.state, WhatAHomeHolds::Held(held) if held.identity == identity)
    });
    let written = written_homes(home, ccs);
    let names_the = |names: &[String], address: &str| {
        names
            .iter()
            .any(|name| names_address(name, address) == Some(true))
    };
    let nowhere = WhatAHomeHolds::NoFolder;
    let mut free: Vec<AFreeHome> = Vec::new();
    for (folder, names) in &written {
        let holds = read
            .iter()
            .find(|read| read.folder == *folder)
            .map_or(&nowhere, |read| &read.state);
        if !aac_may_write_here(holds, None) {
            continue;
        }
        let remembered = seen.get(&codex_renew::tag_of(&folder.join("auth.json")));
        let named = names_the(names, address);
        let anothers = remembered.is_some_and(|seen| {
            seen.identity != identity && !(named && !names_the(names, &seen.address))
        });
        free.push(AFreeHome {
            folder: folder.clone(),
            named_for_the_account: named,
            named_and_emptied: named && matches!(holds, WhatAHomeHolds::Empty),
            unnamed_without_a_file: names
                .iter()
                .any(|name| names_address(name, address).is_none())
                && matches!(holds, WhatAHomeHolds::NoFile),
            remembers_the_account: remembered.is_some_and(|seen| seen.identity == identity),
            anothers,
        });
    }
    let theirs: Vec<&AFreeHome> = free.iter().filter(|home| !home.anothers).collect();
    if let Some(called) = choose(&theirs, shares_the_address && holds_a_login) {
        let its_own = theirs.iter().any(|home| {
            home.folder == called && (home.named_for_the_account || home.remembers_the_account)
        });
        return Some(if its_own {
            SignedOut::ItsOwnHome(called)
        } else {
            SignedOut::OnlyALastResort(called)
        });
    }
    let all: Vec<&AFreeHome> = free.iter().collect();
    choose(&all, shares_the_address && holds_a_login).map(SignedOut::OnlyALastResort)
}

fn the_only_one<'a>(homes: impl IntoIterator<Item = &'a AFreeHome>) -> Option<PathBuf> {
    let mut found = homes.into_iter();
    match (found.next(), found.next()) {
        (Some(one), None) => Some(one.folder.clone()),
        _ => None,
    }
}

fn choose(homes: &[&AFreeHome], one_address_two_workspaces_holds_a_login: bool) -> Option<PathBuf> {
    let of = |keep: fn(&AFreeHome) -> bool| {
        the_only_one(homes.iter().copied().filter(|home| keep(home)))
    };
    let named: Vec<&AFreeHome> = homes
        .iter()
        .copied()
        .filter(|home| home.named_for_the_account)
        .collect();
    let counted: Vec<&AFreeHome> = if named.len() == 1 && named[0].named_and_emptied {
        named
    } else {
        named
            .into_iter()
            .filter(|home| !home.named_and_emptied)
            .collect()
    };
    of(|home| home.remembers_the_account)
        .or_else(|| of(|home| home.remembers_the_account && home.named_for_the_account))
        .or_else(|| {
            if counted.is_empty() || one_address_two_workspaces_holds_a_login {
                of(|home| home.unnamed_without_a_file)
            } else {
                the_only_one(counted)
            }
        })
}

pub(crate) struct Captured {
    pub(crate) row: Value,
    pub(crate) file: PathBuf,
    pub(crate) rank: HomeRank,
    pub(crate) login: Option<ToolCodexLogin>,
    pub(crate) ends_at: Option<i64>,
    pub(crate) renewable: bool,
}

fn folded(mut rows: Vec<Captured>) -> Vec<Captured> {
    let locator = |captured: &Captured| captured.row["locator"].as_str().map(str::to_owned);
    rows.sort_by(|a, b| {
        a.rank
            .cmp(&b.rank)
            .then_with(|| locator(a).cmp(&locator(b)))
    });
    let key = |captured: &Captured| {
        std::fs::canonicalize(&captured.file).unwrap_or_else(|_| captured.file.clone())
    };
    let mut out: Vec<Captured> = Vec::new();
    for row in rows {
        let file = key(&row);
        match out.iter_mut().find(|held| key(held) == file) {
            Some(held) => {
                let mut selectors: Vec<String> = held.row["selectors"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .chain(row.row["selectors"].as_array().into_iter().flatten())
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect();
                selectors.sort();
                selectors.dedup();
                held.row["selectors"] = json!(selectors);
                held.renewable = held.renewable || row.renewable;
                held.ends_at = match (held.ends_at, row.ends_at) {
                    (Some(before), Some(after)) => Some(before.max(after)),
                    (before, after) => before.or(after),
                };
            }
            None => out.push(row),
        }
    }
    out
}

impl Captured {
    pub(crate) fn facts(&self) -> Value {
        json!({
            "locator": self.row["locator"],
            "identity": self.row["identity"]["key"],
            "endsAt": self.ends_at,
            "refreshTokenPresent": self.renewable,
        })
    }
}

fn claude_candidates(home: &Path, ccs: &Path) -> Option<Vec<Value>> {
    captured_claude(home, ccs)
        .map(|captured| captured.into_iter().map(|captured| captured.row).collect())
}

pub(crate) struct CodexInventory {
    pub(crate) candidates: Vec<Value>,
    pub(crate) logins: Vec<Value>,
    pub(crate) homes: CodexHomes,
}

pub(crate) fn codex_inventory(home: &Path, ccs: &Path) -> Option<CodexInventory> {
    let now = aac_core::UtcMs::now().ok().map(|clock| clock.get() as i64);
    let read = read_codex_homes(home, ccs, now)?;
    remember_what_was_seen(home, &read);
    let candidates = captured_of_codex(&read)
        .into_iter()
        .map(|captured| captured.row)
        .collect();
    let logins = factual_logins_of_codex(&read);
    let homes = codex_homes(home, ccs, read);
    Some(CodexInventory {
        candidates,
        logins,
        homes,
    })
}

pub(crate) enum WhatAHomeHolds {
    Held(Box<HeldHome>),
    Keyed,
    NoFolder,
    NoFile,
    Empty,
    Unaccounted,
    Unreadable { replaceable: bool },
}

pub(crate) struct HeldHome {
    identity: String,
    address: String,
    account: String,
    email: String,
    plan: Option<String>,
    id_token: String,
    access_token: String,
    last_refresh: Option<String>,
    binding: Value,
    tokens: Value,
    ended: bool,
    renewable: bool,
    refused: bool,
}

struct ReadHome {
    folder: PathBuf,
    selectors: Vec<String>,
    rank: HomeRank,
    state: WhatAHomeHolds,
}

fn login_facts(tokens: &Value) -> (Option<i64>, bool) {
    (
        jwt(&tokens["access_token"])
            .get("exp")
            .and_then(Value::as_i64)
            .and_then(|seconds| seconds.checked_mul(1000)),
        tokens["refresh_token"]
            .as_str()
            .is_some_and(|token| !token.is_empty()),
    )
}

fn what_codex_uses(raw: &Value) -> CodexMode {
    if let Some(mode) = raw["auth_mode"].as_str() {
        return if mode.eq_ignore_ascii_case("chatgpt") {
            CodexMode::ChatGpt
        } else {
            CodexMode::AKey
        };
    }
    let text = |field: &str| {
        raw.get(field)
            .and_then(Value::as_str)
            .is_some_and(|value| !value.is_empty())
    };
    let keys = |field: &str| {
        raw.get(field)
            .and_then(Value::as_object)
            .is_some_and(|value| !value.is_empty())
    };
    if text("personal_access_token")
        || text("OPENAI_API_KEY")
        || keys("bedrock_api_key")
        || keys("bedrock_access_keys")
    {
        return CodexMode::AKey;
    }
    CodexMode::ChatGpt
}

enum CodexMode {
    ChatGpt,
    AKey,
}

fn what_the_bytes_hold(raw: &Value, now: Option<i64>) -> WhatAHomeHolds {
    if matches!(what_codex_uses(raw), CodexMode::AKey) {
        return WhatAHomeHolds::Keyed;
    }
    let tokens = &raw["tokens"];
    let has_tokens = ["id_token", "access_token"].iter().any(|field| {
        tokens[field]
            .as_str()
            .is_some_and(|value| !value.is_empty())
    });
    if !has_tokens {
        return WhatAHomeHolds::Empty;
    }
    let login = match proof::scope_opt(|| codex_principal(raw)) {
        Some(Some(login)) => login,
        Some(None) => return WhatAHomeHolds::Unaccounted,
        None => return WhatAHomeHolds::Unreadable { replaceable: false },
    };
    let (ends_at, renewable) = login_facts(tokens);
    WhatAHomeHolds::Held(Box::new(HeldHome {
        identity: identity_key("codex", &login.binding),
        address: login.email.to_lowercase(),
        account: login.account,
        email: login.email,
        plan: login.plan,
        id_token: login.id_token.to_owned(),
        access_token: login.access_token.to_owned(),
        last_refresh: raw["last_refresh"].as_str().map(str::to_owned),
        binding: login.binding,
        tokens: tokens.clone(),
        ended: now.is_some_and(|now| ends_at.is_some_and(|ends| ends <= now)),
        renewable,
        refused: false,
    }))
}

fn read_codex_home(folder: &Path, state_folder: &Path, now: Option<i64>) -> WhatAHomeHolds {
    let Some(there) = proof::scope_opt(|| metadata(folder)) else {
        return WhatAHomeHolds::Unreadable { replaceable: false };
    };
    if !there.is_some_and(|meta| meta.is_dir()) {
        return WhatAHomeHolds::NoFolder;
    }
    let file = folder.join("auth.json");
    let Some(exists) = proof::scope_opt(|| metadata(&file)) else {
        return WhatAHomeHolds::Unreadable { replaceable: false };
    };
    match exists {
        None => return WhatAHomeHolds::NoFile,
        Some(meta) if !meta.is_file() => return WhatAHomeHolds::Unreadable { replaceable: false },
        Some(_) => {}
    }
    let Some(bytes) = proof::scope_opt(|| present(&file, CORE_CAP, false)).flatten() else {
        return WhatAHomeHolds::Unreadable { replaceable: false };
    };
    let Some(raw) = proof::scope_opt(|| object(&bytes, CORE_CAP)).flatten() else {
        return WhatAHomeHolds::Unreadable { replaceable: true };
    };
    let mut holds = what_the_bytes_hold(&raw, now);
    if let WhatAHomeHolds::Held(held) = &mut holds {
        held.refused = login_facts(&held.tokens).0.is_some_and(|expires| {
            codex_renew::the_memory_refused_this_login(
                state_folder,
                folder,
                expires,
                held.last_refresh.as_deref(),
            )
        });
    }
    holds
}

fn remember_what_was_seen(home: &Path, read: &[ReadHome]) {
    let seen: Vec<codex_renew::SeenHome> = read
        .iter()
        .filter_map(|read| match &read.state {
            WhatAHomeHolds::Held(held) => Some(codex_renew::SeenHome {
                folder: read.folder.clone(),
                identity: held.identity.clone(),
                address: held.address.clone(),
            }),
            _ => None,
        })
        .collect();
    codex_renew::remember_seen_homes(&home.join(".ccs"), &seen);
}

fn read_codex_homes(home: &Path, ccs: &Path, now: Option<i64>) -> Option<Vec<ReadHome>> {
    if !cfg!(target_os = "linux")
        || !home.is_absolute()
        || !proof::ascii(&home.to_string_lossy())
        || !proof::ascii(&ccs.to_string_lossy())
    {
        return None;
    }
    proof::scope_opt(|| {
        let mut roots = roots(home, ccs, "codex");
        let listed = std::mem::take(&mut roots.listed);
        let mut homes: Vec<ReadHome> = Vec::new();
        for (folder, selectors) in listed {
            if !folder.starts_with(home) && !folder.starts_with(ccs) {
                proof::reject();
                continue;
            }
            if let Some(known) = homes.iter_mut().find(|known| known.folder == folder) {
                known.selectors.extend(selectors);
                continue;
            }
            if homes.len() >= 256 {
                break;
            }
            let rank = roots.rank(&folder);
            let state = proof::scope_opt(|| read_codex_home(&folder, &home.join(".ccs"), now))
                .unwrap_or(WhatAHomeHolds::Unreadable { replaceable: false });
            homes.push(ReadHome {
                folder,
                selectors,
                rank,
                state,
            });
        }
        for read in &mut homes {
            read.selectors.sort();
            read.selectors.dedup();
        }
        homes
    })
}

fn captured_codex(home: &Path, ccs: &Path, damaged: Damaged) -> Option<Vec<Captured>> {
    let now = aac_core::UtcMs::now().ok().map(|clock| clock.get() as i64);
    let homes = read_codex_homes(home, ccs, now)?;
    if damaged == Damaged::Refuses
        && homes
            .iter()
            .any(|read| matches!(read.state, WhatAHomeHolds::Unreadable { .. }))
    {
        return None;
    }
    Some(captured_of_codex(&homes))
}

fn captured_of_codex(homes: &[ReadHome]) -> Vec<Captured> {
    let mut unique: Vec<Captured> = Vec::new();
    for read in homes {
        let WhatAHomeHolds::Held(held) = &read.state else {
            continue;
        };
        let storage = read.folder.join("auth.json");
        let revision = json!([held.tokens, held.binding]);
        let private = json!({
            "_token": held.access_token,
            "_account": held.account,
            "_loginChangedAt": held.last_refresh,
        });
        let mut item = json!({
            "locator": the_locator_a_row_and_its_home_both_carry("codex", &storage),
            "selectors": read.selectors,
            "identity": {"kind":"codex-principal-v1","key":held.identity},
            "revision": digest(&revision),
            "email": held.email,
            "plan": held.plan,
        });
        item.as_object_mut()
            .expect("candidate")
            .extend(private.as_object().expect("private").clone());
        let ends_at = login_facts(&held.tokens).0;
        if let Some(old) = unique
            .iter_mut()
            .find(|captured| captured.row["locator"] == item["locator"])
        {
            let mut selectors: Vec<_> = old.row["selectors"]
                .as_array()
                .into_iter()
                .flatten()
                .chain(item["selectors"].as_array().into_iter().flatten())
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            selectors.sort();
            selectors.dedup();
            old.row["selectors"] = json!(selectors);
            old.renewable = old.renewable || held.renewable;
            old.ends_at = match (old.ends_at, ends_at) {
                (Some(before), Some(after)) => Some(before.max(after)),
                (before, after) => before.or(after),
            };
        } else if unique.len() < 64 {
            unique.push(Captured {
                row: item,
                file: storage,
                rank: read.rank,
                login: Some(ToolCodexLogin {
                    folder: read.folder.clone(),
                    identity: held.identity.clone(),
                    account: held.account.clone(),
                    email: held.email.clone(),
                    last_refresh: held.last_refresh.clone(),
                    id_token: held.id_token.clone(),
                    access_token: held.access_token.clone(),
                }),
                ends_at,
                renewable: held.renewable,
            });
        }
    }
    unique
}

fn captured_claude(home: &Path, ccs: &Path) -> Option<Vec<Captured>> {
    if !cfg!(target_os = "linux")
        || !home.is_absolute()
        || !proof::ascii(&home.to_string_lossy())
        || !proof::ascii(&ccs.to_string_lossy())
    {
        return None;
    }
    proof::scope_opt(|| {
        let mut unique: Vec<Captured> = Vec::new();
        let mut roots = roots(home, ccs, "claude");
        let listed = std::mem::take(&mut roots.listed);
        for (root, selectors) in listed {
            if !root.starts_with(home) && !root.starts_with(ccs) {
                proof::reject();
                continue;
            }
            let metadata_path = if root == home.join(".claude") {
                home.join(".claude.json")
            } else {
                root.join(".claude.json")
            };
            let raw = claude_metadata(&metadata_path);
            let account = &raw["oauthAccount"];
            let (Some(account_id), Some(org_id), Some(address)) = (
                uuid(&account["accountUuid"]),
                uuid(&account["organizationUuid"]),
                email(&account["emailAddress"], false),
            ) else {
                continue;
            };
            let storage = root.join(".credentials.json");
            let credentials = foreign(&storage, CORE_CAP).unwrap_or(Value::Null);
            let oauth = &credentials["claudeAiOauth"];
            if secret(&oauth["accessToken"]).is_none() {
                continue;
            }
            let plan = desktop_text(&oauth["subscriptionType"], 64);
            let binding = json!([account_id, org_id]);
            let revision = json!([oauth, account_id, org_id, address]);
            let private = json!({
                "_token":secret(&oauth["accessToken"]),
                "_account":account_id,
                "_organization":org_id,
                "_expires":oauth["expiresAt"].as_f64().filter(|n| n.is_finite()).and(oauth.get("expiresAt").cloned()),
            });
            let mut item = json!({
                "locator": the_locator_a_row_and_its_home_both_carry("claude", &storage),
                "selectors": selectors,
                "identity": {"kind":"claude-account-org-v1","key":identity_key("claude", &binding)},
                "revision": digest(&revision),
                "email": address,
                "plan": plan,
            });
            item.as_object_mut()
                .expect("candidate")
                .extend(private.as_object().expect("private").clone());
            if let Some(old) = unique
                .iter_mut()
                .find(|captured| captured.row["locator"] == item["locator"])
            {
                let mut selectors: Vec<_> = old.row["selectors"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .chain(item["selectors"].as_array().into_iter().flatten())
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect();
                selectors.sort();
                selectors.dedup();
                old.row["selectors"] = json!(selectors);
            } else if unique.len() < 64 {
                unique.push(Captured {
                    row: item,
                    file: storage,
                    rank: roots.rank(&root),
                    login: None,
                    ends_at: None,
                    renewable: false,
                });
            }
        }
        unique
    })
}

/// One read-once verified snapshot of a tool-owned Codex login, captured without its refresh token
/// or rotation metadata so a reset read or send can never renew or write to T3's live home.
#[derive(Clone, PartialEq, Eq)]
pub struct ToolCodexLogin {
    /// The tool-owned folder this snapshot came from (never passed as `CODEX_HOME` to Codex).
    pub folder: PathBuf,
    /// The identity key of this login, the same digest a pin carries.
    pub identity: String,
    /// The workspace `chatgpt_account_id` proved by the same read.
    pub account: String,
    /// The `id_token` email proved by the same read.
    pub email: String,
    /// The `last_refresh` RFC 3339 stamp from the same read, when present.
    pub last_refresh: Option<String>,
    id_token: String,
    access_token: String,
}

impl ToolCodexLogin {
    /// The `id_token` JWT captured in the same verified read.
    pub fn id_token(&self) -> &str {
        &self.id_token
    }

    /// The current `access_token` captured in the same verified read.
    pub fn access_token(&self) -> &str {
        &self.access_token
    }
}

impl std::fmt::Debug for ToolCodexLogin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolCodexLogin")
            .field("folder", &self.folder)
            .field("identity", &self.identity)
            .field("account", &self.account)
            .field("email", &self.email)
            .field("last_refresh", &self.last_refresh)
            .field("tokens", &"[redacted]")
            .finish()
    }
}

/// What [`codex_tool_login`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolLogin {
    /// One read-once verified snapshot of the tool-owned login (refresh token stripped).
    Found(ToolCodexLogin),
    /// No tool-owned login has the identity.
    Absent,
    /// The logins could not be listed (an unproven file, or a platform without the native
    /// Codex inventory): nothing is known, never a guess.
    NotListed,
}

fn tool_owned(row: &Value) -> bool {
    let selectors: Vec<&str> = row["selectors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    selectors.iter().any(|s| *s == "t3" || *s == "discover")
        && selectors
            .iter()
            .all(|s| !s.starts_with("codex-profile:") || *s == "codex-profile:default")
}

fn captured_logins(
    home: &Path,
    ccs: &Path,
    identity: &str,
    damaged: Damaged,
) -> Option<Vec<Captured>> {
    if !cfg!(target_os = "linux")
        || !home.is_absolute()
        || !proof::ascii(&home.to_string_lossy())
        || !proof::ascii(&ccs.to_string_lossy())
    {
        return None;
    }
    let listed = captured_codex(home, ccs, damaged)?;
    Some(folded(
        listed
            .into_iter()
            .filter(|captured| {
                tool_owned(&captured.row)
                    && captured.row["identity"]["kind"] == "codex-principal-v1"
                    && captured.row["identity"]["key"] == identity
                    && captured.login.is_some()
            })
            .collect(),
    ))
}

/// Every tool-owned Codex login of `identity` on this computer: the login homes T3's instances
/// name, then T3 folders no instance uses, then the rest, each group by lowest locator. They are
/// found with the same discovery and tool-owned rule as [`codex_tool_login`]; two paths to one
/// file are one login. Read-only, and the refresh token is stripped from every entry.
pub(crate) fn codex_tool_logins(home: &Path, ccs: &Path, identity: &str) -> Vec<ToolCodexLogin> {
    captured_logins(home, ccs, identity, Damaged::Refuses)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|captured| captured.login)
        .collect()
}

/// The facts of every tool-owned Codex login file of this computer, for the inventory answer:
/// locator, identity key, when the access token ends, and whether there is something to renew with.
fn factual_logins_of_codex(homes: &[ReadHome]) -> Vec<Value> {
    folded(
        captured_of_codex(homes)
            .into_iter()
            .filter(|captured| tool_owned(&captured.row) && captured.login.is_some())
            .collect(),
    )
    .iter()
    .map(|captured| captured.facts())
    .collect()
}

fn the_key_a_page_names_a_home_back_by(folder: &Path) -> String {
    digest(&json!([
        "codex-home",
        folder.to_string_lossy().replace('\\', "/")
    ]))
}

fn the_locator_a_row_and_its_home_both_carry(provider: &str, storage: &Path) -> String {
    digest(&json!([
        provider,
        storage.to_string_lossy().replace('\\', "/")
    ]))
}

fn home_locator(folder: &Path) -> String {
    the_locator_a_row_and_its_home_both_carry("codex", &folder.join("auth.json"))
}

pub(crate) struct AccountAHomeMayServe {
    pub(crate) identity: String,
    pub(crate) needs_signin: bool,
    pub(crate) proof: &'static str,
}

pub(crate) struct AHomeAndTheAccountsItOffers {
    pub(crate) key: String,
    pub(crate) folder: PathBuf,
    pub(crate) terminal: bool,
    pub(crate) locator: String,
    pub(crate) offer: Option<AccountAHomeMayServe>,
}

pub(crate) struct CodexHomes {
    pub(crate) list: Vec<AHomeAndTheAccountsItOffers>,
    pub(crate) unreadable: Vec<String>,
    pub(crate) damaged_saved_home_selectors: Vec<String>,
}

fn of_a_tool(selectors: &[String]) -> bool {
    selectors
        .iter()
        .any(|selector| selector == "t3" || selector == "discover")
}

fn unreadable_here(holds: &WhatAHomeHolds) -> bool {
    matches!(
        holds,
        WhatAHomeHolds::Unreadable { .. } | WhatAHomeHolds::Unaccounted
    )
}

pub(crate) fn aac_may_write_here(holds: &WhatAHomeHolds, identity: Option<&str>) -> bool {
    match holds {
        WhatAHomeHolds::Held(held) => identity == Some(held.identity.as_str()),
        WhatAHomeHolds::NoFile | WhatAHomeHolds::Empty => true,
        WhatAHomeHolds::Unreadable { replaceable } => *replaceable,
        WhatAHomeHolds::Keyed | WhatAHomeHolds::NoFolder | WhatAHomeHolds::Unaccounted => false,
    }
}

pub(crate) fn the_object_in(bytes: &[u8]) -> Option<Value> {
    proof::scope_opt(|| object(bytes, CORE_CAP)).flatten()
}

pub(crate) fn what_the_file_holds(bytes: Option<&[u8]>) -> WhatAHomeHolds {
    let Some(bytes) = bytes else {
        return WhatAHomeHolds::NoFile;
    };
    let Some(raw) = the_object_in(bytes) else {
        return WhatAHomeHolds::Unreadable { replaceable: true };
    };
    what_the_bytes_hold(&raw, None)
}

pub(crate) fn what_a_home_holds(folder: &Path, ccs: &Path) -> WhatAHomeHolds {
    let now = aac_core::UtcMs::now().ok().map(|clock| clock.get() as i64);
    proof::scope_opt(|| read_codex_home(folder, ccs, now))
        .unwrap_or(WhatAHomeHolds::Unreadable { replaceable: false })
}

fn written_homes(home: &Path, ccs: &Path) -> Vec<(PathBuf, Vec<String>)> {
    let mut folders: Vec<(PathBuf, Vec<String>)> = Vec::new();
    for instance in t3_instances(home, ccs, "codex") {
        let folder = home_of_instance(home, "codex", &instance);
        match folders.iter_mut().find(|(known, _)| *known == folder) {
            Some((_, names)) => names.push(instance.name),
            None => folders.push((folder, vec![instance.name])),
        }
    }
    folders
}

fn codex_homes(home: &Path, ccs: &Path, read: Vec<ReadHome>) -> CodexHomes {
    let terminal = home.join(".codex");
    let seen = codex_renew::seen_homes(&home.join(".ccs"));
    let written = written_homes(home, ccs);
    let mut folders: Vec<PathBuf> = vec![terminal.clone()];
    for read in &read {
        if of_a_tool(&read.selectors) && !folders.contains(&read.folder) {
            folders.push(read.folder.clone());
        }
    }
    let mut list: Vec<AHomeAndTheAccountsItOffers> = Vec::new();
    let mut unreadable: Vec<String> = Vec::new();
    let mut damaged_saved_home_selectors: Vec<String> = read
        .iter()
        .filter(|read| matches!(read.state, WhatAHomeHolds::Unreadable { .. }))
        .flat_map(|read| read.selectors.iter().cloned())
        .collect();
    let mut read: std::collections::BTreeMap<PathBuf, ReadHome> = read
        .into_iter()
        .map(|read| (read.folder.clone(), read))
        .collect();
    for folder in folders.iter().take(256) {
        let Some(here) = read.remove(folder) else {
            continue;
        };
        let an_instance_writes_here = written.iter().any(|(written, _)| written == folder);
        let seen = seen
            .get(&codex_renew::tag_of(&folder.join("auth.json")))
            .filter(|_| an_instance_writes_here && aac_may_write_here(&here.state, None));
        let offer = match (&here.state, seen) {
            (WhatAHomeHolds::Held(held), _)
                if (an_instance_writes_here || *folder == terminal)
                    && held.ended
                    && (held.refused || !held.renewable) =>
            {
                Some((held.identity.clone(), "login"))
            }
            (_, Some(seen)) => Some((seen.identity.clone(), "memory")),
            _ => None,
        }
        .map(|(identity, proof)| AccountAHomeMayServe {
            identity,
            needs_signin: true,
            proof,
        });
        let key = the_key_a_page_names_a_home_back_by(folder);
        if unreadable_here(&here.state) {
            unreadable.push(key.clone());
        }
        list.push(AHomeAndTheAccountsItOffers {
            key,
            folder: here.folder,
            terminal: *folder == terminal,
            locator: home_locator(folder),
            offer,
        });
    }
    damaged_saved_home_selectors.sort();
    damaged_saved_home_selectors.dedup();
    CodexHomes {
        list,
        unreadable,
        damaged_saved_home_selectors,
    }
}

pub(crate) fn the_homes_a_page_may_name_back(homes: &CodexHomes) -> Vec<Value> {
    homes
        .list
        .iter()
        .map(|home| {
            let offers: Vec<Value> = home
                .offer
                .iter()
                .map(|offer| {
                    json!({
                        "identity": offer.identity,
                        "needsSignIn": offer.needs_signin,
                        "proof": offer.proof,
                    })
                })
                .collect();
            json!({
                "key": home.key,
                "kind": if home.terminal { "terminal" } else { "t3" },
                "locator": home.locator,
                "offers": offers,
            })
        })
        .collect()
}

pub(crate) fn the_home_a_page_named_while_it_still_offers_that_account(
    home: &Path,
    ccs: &Path,
    key: &str,
    identity: &str,
) -> Option<PathBuf> {
    let now = aac_core::UtcMs::now().ok().map(|clock| clock.get() as i64);
    codex_homes(home, ccs, read_codex_homes(home, ccs, now)?)
        .list
        .into_iter()
        .find(|home| {
            home.key == key
                && home
                    .offer
                    .as_ref()
                    .is_some_and(|offer| offer.identity == identity && offer.needs_signin)
        })
        .map(|home| home.folder)
}

/// Central Logins step 3 reset claims: the tool-owned Codex login (a T3 instance's home or the
/// computer's own `~/.codex`, never an AAC saved copy) whose identity key is `identity`. It is found
/// with the quota inventory's own discovery and identity rule; when several match, a T3 instance's
/// own login home wins, then the lowest locator. Read-only: captures the file once into memory and
/// strips the refresh token so callers can run Codex only in a private sanitized temporary home.
pub fn codex_tool_login(home: &Path, ccs: &Path, identity: &str) -> ToolLogin {
    let Some(found) = captured_logins(home, ccs, identity, Damaged::Refuses) else {
        return ToolLogin::NotListed;
    };
    if found.is_empty() {
        return ToolLogin::Absent;
    }
    match found.into_iter().next().and_then(|captured| captured.login) {
        Some(login) => ToolLogin::Found(login),
        None => ToolLogin::Absent,
    }
}
fn py_truth(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}
pub(super) fn unavailable(args: &Value) -> Value {
    if args["action"] == "collect" {
        dispatch::failure("unavailable", &Value::Null, &Value::Null)
    } else {
        json!({"version":1,"action":"inventory","candidates":[],"failed":true})
    }
}
pub(crate) fn run_with_adapter(args: &Value, mut adapter: impl Adapter) -> Value {
    let Ok(clock) = aac_core::UtcMs::now() else {
        return unavailable(args);
    };
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return unavailable(args);
    };
    runtime.block_on(dispatch::execute(args, &mut adapter, clock.get() as i64))
}
pub(crate) fn run(args: &Value) -> Result<Value, Failure> {
    if args["unprovenRawRequest"] == true {
        return Ok(unproven(args));
    }
    if args["provider"] == "claude" {
        return Ok(run_with_adapter(args, claude::Claude));
    }
    let provider = args["provider"].as_str().unwrap_or("");
    if provider == "codex" {
        return Ok(core::run(args));
    }
    if crate::failover_additional::handles(provider) || crate::failover_special::handles(provider) {
        return Ok(run_with_adapter(args, console::Console::new()));
    }
    Ok(unavailable(args))
}

#[cfg(test)]
mod table_tests {
    use super::*;

    fn inventory(provider: &str, home: &Path) -> Value {
        run(&json!({
            "version": 1,
            "action": "inventory",
            "provider": provider,
            "homeDir": home.to_string_lossy(),
            "ccsDir": home.join(".ccs").to_string_lossy(),
        }))
        .expect("inventory")
    }

    #[test]
    fn antigravity_inventory_uses_the_native_console_adapter() {
        let home = tempfile::tempdir().expect("home");
        let answer = inventory("antigravity", home.path());
        assert_ne!(answer, proof::fallback(), "Antigravity must not delegate");
        assert!(answer["candidates"].is_array(), "{answer}");
    }

    #[cfg(unix)]
    #[test]
    fn unix_confirmed_t3_antigravity_sign_in_is_listed_and_read_on_a_staged_copy() {
        let usage = r#"{"status":"SUCCESS","command":{"name":"usage","data":{"groups":[{"name":"Gemini Models","buckets":[{"id":"gemini-5h","name":"5-Hour Limit Remaining","window":"5h","remaining_fraction":0.75,"reset_time":"2099-12-03T04:00:00Z"},{"id":"gemini-weekly","name":"Weekly Limit","window":"weekly","reset_time":"2099-12-08T04:00:00Z"}]}]}}}"#;
        let fixture = ConfirmedT3::new(&format!("#!/bin/sh\nprintf '%s' '{usage}'\n"));
        let candidate = fixture.candidate();
        let read = fixture.collect(&candidate);
        if !cfg!(target_os = "linux") {
            assert!(read["sample"].is_null(), "{read}");
            assert_eq!(
                read["failureCode"], "provider_error",
                "a platform without the reading says so rather than invent a limit: {read}"
            );
            fixture.assert_untouched();
            return;
        }
        assert!(read["failureCode"].is_null(), "{read}");
        assert_eq!(read["sample"]["status"], "ok", "{read}");
        let crate::agy_usage::AgyUsageOutcome::Ok { summary } =
            crate::agy_usage::parse_agy_usage_output(Some(0), usage.as_bytes(), b"")
        else {
            panic!("the fixture is an agy usage answer");
        };
        let essence = |windows: &Value| -> Vec<Value> {
            windows
                .as_array()
                .into_iter()
                .flatten()
                .map(|window| {
                    let reset = window["resetAt"]
                        .as_str()
                        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                        .map(|at| at.timestamp());
                    let key = window["key"]
                        .as_str()
                        .map(|key| key.trim_start_matches("cli-"));
                    json!([
                        key,
                        window["usedPercent"],
                        window["windowMinutes"],
                        window["kind"],
                        reset
                    ])
                })
                .collect()
        };
        let keys: Vec<&str> = read["sample"]["windows"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|window| window["key"].as_str())
            .collect();
        assert!(
            !keys.is_empty() && keys.iter().all(|key| key.starts_with("cli-")),
            "Home places T3 and CLI readings by their cli- names: {keys:?}"
        );
        assert_eq!(
            essence(&read["sample"]["windows"]),
            essence(&json!(crate::agy_usage::summary_windows(&summary))),
            "the fallback reads windows the way the VM does: {read}"
        );
        assert_eq!(read["sample"]["windows"][0]["usedPercent"], 25.0, "{read}");
        assert_eq!(
            read["sample"]["windows"].as_array().map(Vec::len),
            Some(1),
            "a bucket with only a reset time is not read as used up: {read}"
        );
        fixture.assert_untouched();
    }

    #[cfg(unix)]
    #[test]
    fn unix_t3_antigravity_plan_without_quota_is_reported_as_a_definite_answer() {
        let fixture = ConfirmedT3::new(
            "#!/bin/sh\necho 'This account has a plan without quota.' >&2\nexit 2\n",
        );
        let read = fixture.collect(&fixture.candidate());
        let definite = if cfg!(target_os = "linux") {
            "inactive_subscription"
        } else {
            "provider_error"
        };
        assert!(read["sample"].is_null(), "{read}");
        assert_eq!(read["failureCode"], definite, "{read}");

        let fixture = ConfirmedT3::new("#!/bin/sh\necho 'service unavailable' >&2\nexit 1\n");
        let read = fixture.collect(&fixture.candidate());
        assert_eq!(read["failureCode"], "provider_error", "{read}");
        fixture.assert_untouched();
    }

    #[cfg(unix)]
    struct ConfirmedT3 {
        _dir: tempfile::TempDir,
        home: PathBuf,
        sign_in: PathBuf,
        original: String,
    }

    #[cfg(unix)]
    impl ConfirmedT3 {
        fn new(agy: &str) -> Self {
            use std::os::unix::fs::PermissionsExt;
            let private = |path: &Path, mode: u32| {
                fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("fixture mode");
            };
            let dir = tempfile::tempdir().expect("fixture home");
            let home = dir.path().canonicalize().expect("canonical home");
            private(&home, 0o700);
            let instance = home.join(
                ".t3/userdata/providers/antigravity/7a892446acca817197bb724e938bc6dac3eed2cacf7be9203eac290f1034d119/antigravity-acp",
            );
            fs::create_dir_all(&instance).expect("T3 instance home");
            let sign_in = instance.join("antigravity-oauth-token");
            let original = json!({
                "auth_method": "consumer",
                "id_token_email": "person@example.com",
                "token": {
                    "access_token": "access-a",
                    "refresh_token": "refresh-a",
                    "token_type": "Bearer",
                    "expiry": "2099-12-30T00:00:00.123456789Z",
                    "expires_in": 3599
                }
            })
            .to_string();
            fs::write(&sign_in, &original).expect("T3 sign-in");
            private(&sign_in, 0o600);
            let cache = home.join(".cache/ai-account-center");
            fs::create_dir_all(&cache).expect("agent cache");
            let answers = cache.join("antigravity-t3-identities.json");
            let refresh_key = aac_core::sha256_hex(
                "antigravity-t3:7a892446acca817197bb724e938bc6dac3eed2cacf7be9203eac290f1034d119:refresh-a",
            );
            fs::write(
                &answers,
                json!({"version": 2, "proofs": {refresh_key: {
                    "email": "person@example.com",
                    "subject": "1234",
                    "access": aac_core::sha256_hex("antigravity-t3-access:access-a"),
                    "verifiedAt": "2026-11-29T00:00:00Z"
                }}})
                .to_string(),
            )
            .expect("remembered answer");
            private(&answers, 0o600);
            let bin = home.join(".local/bin");
            fs::create_dir_all(&bin).expect("agy directory");
            private(&bin, 0o755);
            aac_test_support::write_executable(bin.join("agy"), agy.as_bytes(), 0o700)
                .expect("fake agy");
            Self {
                _dir: dir,
                home,
                sign_in,
                original,
            }
        }

        fn candidate(&self) -> Value {
            let listed = inventory("antigravity", &self.home);
            let candidates = listed["candidates"].as_array().expect("candidates");
            assert_eq!(candidates.len(), 1, "{listed}");
            let candidate = candidates[0].clone();
            assert_eq!(candidate["selectors"], json!(["t3"]));
            assert_eq!(candidate["email"], "person@example.com");
            assert!(candidate.get("_agyToken").is_none(), "{candidate}");
            assert_eq!(listed["loginInventory"][0]["location"], "t3-home");
            candidate
        }

        fn collect(&self, candidate: &Value) -> Value {
            run(&json!({
                "version": 1,
                "action": "collect",
                "provider": "antigravity",
                "homeDir": self.home.to_string_lossy(),
                "ccsDir": self.home.join(".ccs").to_string_lossy(),
                "candidate": candidate,
            }))
            .expect("collect")
        }

        fn assert_untouched(&self) {
            assert_eq!(
                fs::read_to_string(&self.sign_in).expect("sign-in"),
                self.original,
                "T3's sign-in is only read"
            );
        }
    }

    #[test]
    fn omp_cursor_inventory_keeps_its_location_when_grok_supplies_the_session() {
        struct CursorFixture;

        impl Adapter for CursorFixture {
            fn inventory(&mut self, context: &Context) -> Result<Value, ()> {
                let env = BTreeMap::new();
                let env = crate::failover_additional::AdditionalEnv {
                    env_vars: Some(&env),
                    now_secs: Some(1_794_067_200.0),
                    ..Default::default()
                };
                Ok(crate::failover_additional::inventory_with(
                    &context.provider,
                    &context.home,
                    context.platform,
                    Some(&context.ccs),
                    &env,
                )
                .into_inventory_value())
            }

            async fn collect(&mut self, _: &Value, _: &Context) -> Value {
                panic!("inventory must never collect usage")
            }
        }

        let home = tempfile::tempdir().expect("synthetic home");
        let home = home.path().canonicalize().expect("canonical home");
        let omp = home.join(".omp/agent");
        let grok = home.join(".grok");
        fs::create_dir_all(&omp).expect("OMP directory");
        fs::create_dir_all(&grok).expect("Grok directory");
        let now = 1_794_067_200_i64;
        let token = |expiry, tag| {
            let claims = json!({
                "sub": "fixture-subject",
                "iss": "https://issuer.example.invalid",
                "exp": expiry,
            });
            let encoded =
                base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims.to_string());
            format!("fixture.{encoded}.{tag}")
        };
        let omp_token = token(now - 3600, "fixture-omp");
        let grok_token = token(now + 3600, "fixture-grok");
        let row = json!({
            "access": omp_token,
            "expires": (now - 3600) * 1000,
            "email": "fixture@example.invalid",
        });
        let db = rusqlite::Connection::open(omp.join("agent.db")).expect("OMP database");
        db.execute_batch("CREATE TABLE auth_credentials (id INTEGER PRIMARY KEY, provider TEXT, credential_type TEXT, data TEXT, disabled_cause TEXT)")
            .expect("OMP schema");
        db.execute(
            "INSERT INTO auth_credentials VALUES (1, 'cursor', 'oauth', ?1, NULL)",
            [row.to_string()],
        )
        .expect("OMP login");
        drop(db);

        let inventory = || {
            run_with_adapter(
                &json!({
                    "version":1, "action":"inventory", "provider":"cursor",
                    "homeDir":home, "ccsDir":home.join(".ccs"),
                }),
                CursorFixture,
            )
        };
        let before = inventory();
        assert_eq!(before["loginInventory"][0]["location"], "omp");
        let auth = json!({"cursor::session":{"key":grok_token}}).to_string();
        fs::write(grok.join("auth.json"), auth).expect("synthetic Grok login");
        let after = inventory();
        let first = &before["candidates"][0];
        let current = &after["candidates"][0];
        assert_eq!(first["identity"], current["identity"]);
        assert_eq!(first["locator"], current["locator"]);
        assert_ne!(first["revision"], current["revision"]);
        assert!(!after.to_string().contains("fixture-grok"));
        assert_eq!(after["loginInventory"][0]["location"], "omp");
        assert!(
            before["loginInventory"] == after["loginInventory"],
            "the published login inventory stays the same"
        );
    }

    #[test]
    fn synthetic_failover_row_declines_instead_of_reading_opencode_go() {
        if !cfg!(target_os = "linux") {
            return;
        }
        let home = tempfile::tempdir().expect("home");
        let store = home.path().join(".local/share/opencode");
        fs::create_dir_all(&store).expect("store");
        fs::create_dir_all(home.path().join(".ccs")).expect("ccs");
        fs::write(
            store.join("auth.json"),
            r#"{"opencode-go":{"type":"api","key":"sk-fixture-opencode-go"}}"#,
        )
        .expect("auth");
        let control = inventory("opencode-go", home.path());
        assert!(
            control["candidates"]
                .as_array()
                .is_some_and(|c| !c.is_empty()),
            "the fixture holds an OpenCode Go key: {control}"
        );
        for unsupported in ["zz-synthetic", "retired-provider"] {
            let answer = inventory(unsupported, home.path());
            assert_ne!(answer, proof::fallback(), "{unsupported}: {answer}");
            assert_eq!(answer["failed"], true, "{unsupported}: {answer}");
            assert_eq!(answer["candidates"], json!([]), "{unsupported}: {answer}");
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod port_tests {
    use super::*;
    #[test]
    fn stale_collect_request_is_source_changed_without_provider_io() {
        let home = tempfile::tempdir().expect("home");
        let candidate = json!({"locator":"a".repeat(64),"identity":{"kind":"codex-principal-v1","key":"b".repeat(64)},"revision":"c".repeat(64),"email":null,"plan":null,"selectors":["discover"]});
        let args = json!({"version":1,"action":"collect","provider":"codex","homeDir":home.path(),"ccsDir":home.path().join(".ccs"),"candidate":candidate});
        assert_eq!(run(&args).expect("run")["failureCode"], "source_changed");
    }
}

#[cfg(all(test, target_os = "linux"))]
mod inventory_parity_tests {
    use super::*;
    use std::collections::BTreeSet;
    #[test]
    fn core_inventory_never_publishes_private_rows() {
        let home = tempfile::tempdir().expect("synthetic home");
        let claims = json!({"email":"native@example.test","https://api.openai.com/auth":{"chatgpt_account_id":"fixture-account","chatgpt_user_id":"fixture-user","chatgpt_plan_type":"plus"},"sub":"fixture-subject","iss":"fixture-issuer"});
        let encode = |value: &Value| {
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(serde_json::to_vec(value).expect("JWT"))
        };
        let id_token = format!(
            "{}.{}.c2ln",
            encode(&json!({"alg":"none"})),
            encode(&claims)
        );
        let changed = "2020-11-28T00:00:00.000Z";
        let auth = json!({"tokens":{"id_token":id_token,"access_token":"private-fixture-access","account_id":"fixture-account"},"last_refresh":changed});
        for root in [
            home.path().join(".codex"),
            home.path().join(".ccs/codex-instances/saved"),
            home.path().join(".codex-t3/native"),
        ] {
            fs::create_dir_all(&root).expect("root");
            fs::write(
                root.join("auth.json"),
                serde_json::to_vec(&auth).expect("auth"),
            )
            .expect("write");
        }
        let request = json!({"version":1,"action":"inventory","provider":"codex","homeDir":home.path(),"ccsDir":home.path().join(".ccs")});
        let native = run(&request).expect("native");
        assert_eq!(
            native["candidates"].as_array().expect("candidates").len(),
            3
        );
        assert!(!native.to_string().contains("private-fixture-access"));
        let presence = native["loginInventory"].as_array().expect("presence");
        let places: BTreeSet<_> = presence
            .iter()
            .filter_map(|row| row["location"].as_str())
            .collect();
        assert_eq!(
            places,
            BTreeSet::from(["codex-home", "saved-copy", "t3-home"])
        );
        assert!(presence.iter().all(|row| row["changedAt"] == changed));
    }

    #[test]
    fn the_tool_owned_codex_login_for_a_pinned_identity() {
        let home = tempfile::tempdir().expect("synthetic home");
        let encode = |value: &Value| {
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(serde_json::to_vec(value).expect("JWT"))
        };
        let write = |root: &Path, account: &str, email: &str| {
            let claims =
                json!({"email":email,"https://api.openai.com/auth":{"chatgpt_account_id":account}});
            let id_token = format!(
                "{}.{}.c2ln",
                encode(&json!({"alg":"none"})),
                encode(&claims)
            );
            let auth = json!({
                "tokens":{
                    "id_token":id_token,
                    "access_token":"private-fixture-access",
                    "refresh_token":"private-fixture-refresh-never-exposed",
                    "account_id":account
                },
                "last_refresh":"2026-11-28T00:00:00.000Z"
            });
            fs::create_dir_all(root).expect("root");
            fs::write(
                root.join("auth.json"),
                serde_json::to_vec(&auth).expect("auth"),
            )
            .expect("write");
        };
        let ccs = home.path().join(".ccs");
        write(
            &ccs.join("codex-instances/work"),
            "acct-work",
            "work@example.test",
        );
        let request = json!({"version":1,"action":"inventory","provider":"codex","homeDir":home.path(),"ccsDir":ccs});
        let saved = run(&request).expect("inventory");
        let pinned = saved["candidates"][0]["identity"]["key"]
            .as_str()
            .expect("identity")
            .to_owned();
        assert_eq!(
            codex_tool_login(home.path(), &ccs, &pinned),
            ToolLogin::Absent,
            "a saved copy is never the tool-owned login"
        );
        write(
            &home.path().join(".codex-t3/other"),
            "acct-other",
            "other@example.test",
        );
        write(
            &home.path().join(".codex-t3/work"),
            "acct-work",
            "work@example.test",
        );
        let ToolLogin::Found(found) = codex_tool_login(home.path(), &ccs, &pinned) else {
            panic!("expected Found");
        };
        assert_eq!(found.folder, home.path().join(".codex-t3/work"));
        assert_eq!(found.account, "acct-work");
        assert_eq!(found.email, "work@example.test");
        assert_eq!(found.access_token(), "private-fixture-access");
        assert_eq!(
            found.last_refresh.as_deref(),
            Some("2026-11-28T00:00:00.000Z")
        );
        let debug_text = format!("{found:?}");
        assert!(!debug_text.contains("private-fixture-access"));
        assert!(!debug_text.contains("private-fixture-refresh"));
        assert_eq!(
            codex_tool_login(home.path(), &ccs, &"f".repeat(64)),
            ToolLogin::Absent
        );
        let other = home.path().join(".codex-t3/other/auth.json");
        fs::remove_file(&other).expect("remove");
        std::os::unix::fs::symlink(home.path().join(".codex-t3/work/auth.json"), &other)
            .expect("a linked login is unprovable");
        assert_eq!(
            codex_tool_login(home.path(), &ccs, &pinned),
            ToolLogin::NotListed,
            "an unprovable listing is not a lookup"
        );
    }

    #[test]
    fn codex_auth_and_t3_settings_with_floats_and_non_ascii_text_stay_native() {
        let home = tempfile::tempdir().expect("synthetic home");
        let claims = json!({"email":"native@example.test","https://api.openai.com/auth":{"chatgpt_account_id":"fixture-account","chatgpt_user_id":"fixture-user","chatgpt_plan_type":"plus"},"sub":"fixture-subject","iss":"fixture-issuer"});
        let encode = |value: &Value| {
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(serde_json::to_vec(value).expect("JWT"))
        };
        let id_token = format!(
            "{}.{}.c2ln",
            encode(&json!({"alg":"none"})),
            encode(&claims)
        );
        let auth = json!({"tokens":{"id_token":id_token,"access_token":"private-fixture-access","account_id":"fixture-account"},"last_refresh_ratio":0.5,"note":"caf\u{e9}"});
        fs::create_dir_all(home.path().join(".codex")).expect("root");
        fs::write(
            home.path().join(".codex/auth.json"),
            serde_json::to_vec(&auth).expect("auth"),
        )
        .expect("write");
        fs::create_dir_all(home.path().join(".t3/userdata")).expect("t3");
        fs::write(
            home.path().join(".t3/userdata/settings.json"),
            "{\"ratio\": 0.5, \"providerInstances\": {\"codex_me\": {\"driver\": \"codex\", \"displayName\": \"Codex \u{b7} me\"}}}",
        )
        .expect("settings");
        let request = json!({"version":1,"action":"inventory","provider":"codex","homeDir":home.path(),"ccsDir":home.path().join(".ccs")});
        let native = run(&request).expect("native");
        assert_ne!(native, proof::fallback(), "{native}");
        assert!(native.get("failed").is_none(), "{native}");
        assert_eq!(
            native["candidates"].as_array().map(Vec::len),
            Some(1),
            "{native}"
        );
        assert!(!native.to_string().contains("private-fixture-access"));
    }

    #[test]
    fn codex_jwt_with_floats_and_non_ascii_claims_stays_native() {
        let home = tempfile::tempdir().expect("synthetic home");
        let encode = |value: &Value| {
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(serde_json::to_vec(value).expect("JWT"))
        };
        let id_claims = json!({
            "email": "native@example.test",
            "name": "Jos\u{e9} \u{2014} Team",
            "auth_time_ms": 1700000000.5,
            "https://api.openai.com/auth": {
                "chatgpt_account_id": "fixture-account",
                "chatgpt_user_id": "fixture-user",
                "chatgpt_plan_type": "plus"
            },
            "sub": "fixture-subject",
            "iss": "fixture-issuer"
        });
        let access_claims = json!({
            "name": "Jos\u{e9}",
            "score": 0.25,
            "https://api.openai.com/auth": {
                "chatgpt_account_id": "fixture-account",
                "chatgpt_user_id": "fixture-user"
            },
            "sub": "fixture-subject",
            "iss": "fixture-issuer"
        });
        let id_token = format!(
            "{}.{}.c2ln",
            encode(&json!({"alg":"none","ver":1.5})),
            encode(&id_claims)
        );
        let access_token = format!(
            "{}.{}.c2ln",
            encode(&json!({"alg":"none"})),
            encode(&access_claims)
        );
        let auth = json!({
            "tokens": {
                "id_token": id_token,
                "access_token": access_token,
                "account_id": "fixture-account"
            }
        });
        fs::create_dir_all(home.path().join(".codex")).expect("root");
        fs::write(
            home.path().join(".codex/auth.json"),
            serde_json::to_vec(&auth).expect("auth"),
        )
        .expect("write");
        let request = json!({
            "version": 1,
            "action": "inventory",
            "provider": "codex",
            "homeDir": home.path(),
            "ccsDir": home.path().join(".ccs")
        });
        let native = run(&request).expect("native");
        assert_ne!(native, proof::fallback(), "{native}");
        assert!(native.get("failed").is_none(), "{native}");
        let rows = native["candidates"].as_array().expect("candidates");
        assert_eq!(rows.len(), 1, "{native}");
        assert_eq!(rows[0]["email"], "native@example.test");
        assert_eq!(rows[0]["plan"], "plus");
    }

    #[test]
    fn damaged_codex_auth_or_jwt_hides_no_other_account_and_never_falls_back_to_python() {
        let candidate = json!({
            "locator": "a".repeat(64),
            "identity": {"kind": "codex-principal-v1", "key": "b".repeat(64)},
            "revision": "c".repeat(64),
            "email": null,
            "plan": null,
            "selectors": ["discover"]
        });
        let bad_jwt_payload = format!(
            "{}.{}.c2ln",
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(br#"{"alg":"none"}"#),
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b"not-json")
        );
        let cases: [(&str, Vec<u8>); 2] = [
            ("corrupt-auth-json", b"{not valid json".to_vec()),
            (
                "corrupt-jwt-json",
                serde_json::to_vec(&json!({
                    "tokens": {
                        "id_token": bad_jwt_payload,
                        "access_token": "fixture-access",
                        "account_id": "fixture-account"
                    }
                }))
                .expect("auth"),
            ),
        ];
        for (label, bytes) in cases {
            let home = tempfile::tempdir().expect("synthetic home");
            fs::create_dir_all(home.path().join(".codex")).expect("root");
            fs::write(home.path().join(".codex/auth.json"), &bytes).expect("write");

            let inv_req = json!({
                "version": 1,
                "action": "inventory",
                "provider": "codex",
                "homeDir": home.path(),
                "ccsDir": home.path().join(".ccs")
            });
            let inv = run(&inv_req).expect("inventory");
            assert_ne!(inv, proof::fallback(), "{label} inventory: {inv}");
            assert_eq!(inv["action"], "inventory", "{label}: {inv}");
            assert_ne!(inv["failed"], true, "{label}: {inv}");
            assert_eq!(inv["candidates"], json!([]), "{label}: {inv}");
            assert_eq!(
                inv["unreadable"].as_array().map(Vec::len),
                Some(1),
                "{label}: {inv}"
            );

            let col_req = json!({
                "version": 1,
                "action": "collect",
                "provider": "codex",
                "homeDir": home.path(),
                "ccsDir": home.path().join(".ccs"),
                "candidate": candidate
            });
            let col = run(&col_req).expect("collect");
            assert_ne!(col, proof::fallback(), "{label} collect: {col}");
            assert_eq!(col["action"], "collect", "{label}: {col}");
            assert_eq!(col["failureCode"], "unavailable", "{label}: {col}");
            assert!(col["sample"].is_null(), "{label}: {col}");
        }
    }
}

#[cfg(test)]
mod console_port_tests {
    use super::*;

    fn isolated(test: &str) -> bool {
        if std::env::var("AAC_U4_ISOLATED_TEST").as_deref() == Ok(test) {
            return false;
        }
        let home = tempfile::tempdir().expect("isolated child home");
        let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args(["--exact", test, "--nocapture"])
            .env("AAC_U4_ISOLATED_TEST", test)
            .env("HOME", home.path())
            .env("CCS_HOME", home.path().join(".ccs"))
            .env("XDG_CONFIG_HOME", home.path().join(".config"))
            .env("XDG_DATA_HOME", home.path().join(".local/share"))
            .env_remove("BAILIAN_TOKEN_PLAN_API_KEY")
            .output()
            .expect("isolated entrypoint test");
        assert!(
            output.status.success(),
            "{test}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("test result: ok. 1 passed"),
            "{test} did not run exactly one test: {}",
            String::from_utf8_lossy(&output.stdout)
        );
        true
    }
    #[test]
    fn qwen_session_json_with_floats_non_ascii_and_damaged_input() {
        if isolated(
            "failover::console_port_tests::qwen_session_json_with_floats_non_ascii_and_damaged_input",
        ) {
            return;
        }
        let home = tempfile::tempdir().expect("synthetic home");
        let store = home.path().join(".local/share/opencode");
        fs::create_dir_all(&store).expect("store");
        fs::create_dir_all(home.path().join(".ccs")).expect("ccs");
        let packed = json!({
            "cookie": "sid=fixture-one; region=intl",
            "displayName": "Jos\u{e9} \u{2014} Qwen",
            "ratio": 0.75
        })
        .to_string();
        fs::write(
            store.join("auth.json"),
            serde_json::to_vec(&json!({
                "alibaba-token-plan": { "type": "api", "key": packed }
            }))
            .expect("auth"),
        )
        .expect("write");
        let request = json!({
            "version": 1,
            "action": "inventory",
            "provider": "qwen",
            "homeDir": home.path(),
            "ccsDir": home.path().join(".ccs")
        });
        let valid = run(&request).expect("qwen inventory");
        assert_ne!(valid, proof::fallback(), "{valid}");
        let rows = valid["candidates"].as_array().expect("candidates");
        assert_eq!(rows.len(), 1, "{valid}");
        assert_eq!(rows[0]["identity"]["kind"], "qwen-session");

        fs::write(
            store.join("auth.json"),
            serde_json::to_vec(&json!({
                "alibaba-token-plan": { "type": "api", "key": "{broken json" }
            }))
            .expect("damaged auth"),
        )
        .expect("write damaged");
        let damaged = run(&request).expect("qwen damaged inventory");
        assert_ne!(damaged, proof::fallback(), "{damaged}");
        assert_eq!(damaged["candidates"], json!([]), "{damaged}");
    }
    #[test]
    fn muse_native_inventory_uses_dispatcher_and_strips_private_material() {
        if isolated(
            "failover::console_port_tests::muse_native_inventory_uses_dispatcher_and_strips_private_material",
        ) {
            return;
        }
        let home = tempfile::tempdir().expect("synthetic home");
        let root = home.path().join(".ccs/muse-homes/1234abcd/muse");
        fs::create_dir_all(&root).expect("store");
        fs::write(root.join("auth.json"),r#"{"providers":{"meta":{"access_token":"dca:synthetic-U4-native","user_email":"fixture@example.test"}}}"#).expect("auth");
        let result = run(&json!({"version":1,"action":"inventory","provider":"muse","homeDir":home.path(),"ccsDir":home.path().join(".ccs")})).expect("inventory");
        let rows = result["candidates"].as_array().expect("inventory rows");
        assert_eq!(rows.len(), 1, "{result}");
        assert_eq!(rows[0]["identity"]["kind"], "muse-native-credential");
        assert!(!result.to_string().contains("synthetic-U4-native"));
        assert_eq!(rows[0].as_object().expect("public").len(), 6);
    }
    #[test]
    fn stale_console_candidates_fail_without_python_or_network() {
        if isolated(
            "failover::console_port_tests::stale_console_candidates_fail_without_python_or_network",
        ) {
            return;
        }
        let home = tempfile::tempdir().expect("synthetic home");
        for (provider, kind) in [
            ("muse", "muse-native-credential"),
            ("opencode-wallet", "opencode-workspace"),
        ] {
            let candidate = json!({"locator":"a".repeat(64),"identity":{"kind":kind,"key":"b".repeat(64)},"revision":"c".repeat(64),"email":null,"plan":null,"selectors":["discover"]});
            let result=run(&json!({"version":1,"action":"collect","provider":provider,"candidate":candidate,"homeDir":home.path(),"ccsDir":home.path().join(".ccs")})).expect("collect");
            assert_eq!(
                result["failureCode"], "source_changed",
                "{provider}: {result}"
            );
        }
    }
}
