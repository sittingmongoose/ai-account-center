use crate::collector::Collector;
use crate::fsx::{self, home_path, is_dir, is_link, link_inside, skipped};
use crate::util::{self, path_text, realpath};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const SIGNATURE_BUDGET: Duration = Duration::from_secs(2);
const HOMES_MEMORY: &str = "analytics-scan-homes-v1.json";
const T3_SETTINGS_MAX_BYTES: u64 = 1024 * 1024;
const CODEX_HOME_MARKERS: [&str; 2] = ["config.toml", "auth.json"];
const CLAUDE_DIR_MARKERS: [&str; 4] = [".credentials.json", ".claude.json", "shell-snapshots", "file-history"];
const PRESENCE_MAX_ENTRIES: usize = 20_000;
const PRESENCE_MAX_DEPTH: usize = 8;
pub const AGY_DIRS: [&str; 4] = [
    "antigravity",
    "antigravity-cli",
    "antigravity-ide",
    "antigravity-backup",
];

pub type Env = HashMap<String, String>;

pub fn env_from(vars: impl IntoIterator<Item = (String, String)>) -> Env {
    vars.into_iter()
        .map(|(key, value)| (if cfg!(windows) { key.to_uppercase() } else { key }, value))
        .collect()
}

#[derive(Clone, Debug)]
pub struct T3Instance {
    pub id: String,
    pub driver: String,
    pub enabled: bool,
    pub config: Map<String, Value>,
}

pub fn t3_instances(home: &Path) -> Vec<T3Instance> {
    let settings = home.join(".t3").join("userdata").join("settings.json");
    let Some(text) = fsx::read_regular(&settings, T3_SETTINGS_MAX_BYTES) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_slice::<Value>(&text) else {
        return Vec::new();
    };
    let Some(instances) = value.get("providerInstances").and_then(Value::as_object) else {
        return Vec::new();
    };
    instances
        .iter()
        .take(fsx::T3_MAX_HOMES)
        .filter_map(|(id, instance)| {
            let instance = instance.as_object()?;
            Some(T3Instance {
                id: id.clone(),
                driver: instance.get("driver").and_then(Value::as_str).unwrap_or("").to_string(),
                enabled: instance.get("enabled") != Some(&Value::Bool(false)),
                config: instance
                    .get("config")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default(),
            })
        })
        .collect()
}

pub fn env_dir(env: &Env, name: &str, home: &Path) -> Option<PathBuf> {
    let value = util::py_strip(env.get(name)?);
    if value.is_empty() {
        return None;
    }
    let expanded = if value == "~" {
        home.to_path_buf()
    } else if let Some(rest) = value.strip_prefix("~/").or_else(|| value.strip_prefix("~\\")) {
        home.join(rest)
    } else {
        PathBuf::from(value)
    };
    if fsx::absolute_text(&path_text(&expanded)) {
        Some(expanded)
    } else {
        None
    }
}

fn marker_present(path: &Path) -> std::io::Result<bool> {
    match fsx::metadata(path) {
        Ok(_) => Ok(true),
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

fn any_present(path: &Path, names: &[&str]) -> std::io::Result<bool> {
    let mut denied = false;
    for name in names {
        let marker = path.join(name);
        if fsx::is_link(&marker) {
            return Ok(true);
        }
        match marker_present(&marker) {
            Ok(true) => return Ok(true),
            Ok(false) => {}
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => denied = true,
            Err(error) => return Err(error),
        }
    }
    if !denied {
        return Ok(false);
    }
    match fsx::list_dir(path) {
        Ok(entries) => Ok(names.iter().any(|name| entries.iter().any(|entry| entry == name))),
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

fn state_ledger(path: &Path) -> Option<bool> {
    fsx::list_dir(path).ok().map(|entries| {
        entries
            .iter()
            .any(|name| name.starts_with("state_") && name.ends_with(".sqlite"))
    })
}

fn signature_of(path: &Path) -> std::io::Result<(bool, bool, bool)> {
    let mut codex_home = false;
    if any_present(path, &["sessions", "archived_sessions"])? {
        codex_home = any_present(path, &CODEX_HOME_MARKERS)? || state_ledger(path).unwrap_or(true);
    }
    let claude_home = any_present(path, &["projects"])? && any_present(path, &CLAUDE_DIR_MARKERS)?;
    let vibe_home = vibe_home(path)?;
    Ok((codex_home, claude_home, vibe_home))
}

fn vibe_home(path: &Path) -> std::io::Result<bool> {
    let root = path.join("logs").join("session");
    if !fsx::is_dir(&root) {
        return Ok(false);
    }
    let buckets = match fsx::list_dir(&root) {
        Ok(names) => names,
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(false);
        }
        Err(error) => return Err(error),
    };
    for bucket in buckets {
        let folder = root.join(&bucket);
        if !fsx::is_dir(&folder) {
            continue;
        }
        let names = match fsx::list_dir(&folder) {
            Ok(names) => names,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                continue;
            }
            Err(error) => return Err(error),
        };
        if names.iter().any(|name| fsx::is_dir(&folder.join(name).join("journal"))) {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn signature_homes(home: &Path) -> SignatureHomes {
    signature_homes_checked(home, &[], crate::clock::now() + SIGNATURE_BUDGET)
}

#[derive(Clone, Debug, Default)]
pub struct SignatureHomes {
    pub codex: Vec<PathBuf>,
    pub claude: Vec<PathBuf>,
    pub vibe: Vec<PathBuf>,
    pub limit: Option<(usize, Option<usize>)>,
    pub optional_limited: bool,
    pub failures: Vec<(PathBuf, &'static str)>,
}

impl SignatureHomes {
    fn keep(&mut self, path: &Path, (codex, claude, vibe): (bool, bool, bool)) {
        if codex {
            self.codex.push(path.to_path_buf());
        }
        if claude {
            self.claude.push(path.to_path_buf());
        }
        if vibe {
            self.vibe.push(path.to_path_buf());
        }
    }
}

fn unlistable(failures: &mut Vec<(PathBuf, &'static str)>, path: &Path, error: &std::io::Error) {
    if matches!(
        error.kind(),
        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
    ) {
        return;
    }
    failures.push((path.to_path_buf(), fsx::error_cause(error)));
}

pub(crate) fn signature_homes_checked(home: &Path, known: &[PathBuf], deadline: Instant) -> SignatureHomes {
    let mut found: Vec<(PathBuf, (bool, bool, bool))> = Vec::new();
    let mut failures: Vec<(PathBuf, &'static str)> = Vec::new();
    let mut looked = 0usize;
    let mut optional_limited = false;
    for path in known {
        if !enterable(path, home) {
            continue;
        }
        looked += 1;
        match signature_of(path) {
            Ok(markers) => found.push((path.clone(), markers)),
            Err(error) => {
                unlistable(&mut failures, path, &error);
            }
        };
    }
    let reader = match fsx::read_dir(home) {
        Ok(reader) => reader,
        Err(error) => {
            if error.kind() != std::io::ErrorKind::NotFound {
                failures.push((home.to_path_buf(), fsx::error_cause(&error)));
            }
            return SignatureHomes {
                failures,
                ..SignatureHomes::default()
            };
        }
    };
    let mut dirs: Vec<(String, PathBuf)> = Vec::new();
    let mut cut = false;
    for entry in reader {
        if crate::clock::now() >= deadline {
            cut = true;
            break;
        }
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                failures.push((home.to_path_buf(), fsx::error_cause(&error)));
                break;
            }
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if skipped(&name) || name == "PM-Experiments" || fsx::personal_or_cloud(&name) {
            continue;
        }
        let path = home.join(&name);
        if fsx::is_avoided_entry(&path) {
            failures.push((path, "timed_out"));
            continue;
        }
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                failures.push((path, fsx::error_cause(&error)));
                continue;
            }
        };
        if file_type.is_symlink() {
            if link_inside(&path, home).is_none() {
                continue;
            }
            match fsx::metadata(&path) {
                Ok(meta) if meta.is_dir() => {}
                Ok(_) => continue,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    failures.push((path, fsx::error_cause(&error)));
                    continue;
                }
            }
        } else if !file_type.is_dir() {
            continue;
        }
        dirs.push((name, path));
    }
    dirs.sort_by(|a, b| a.0.cmp(&b.0));
    if !cut {
        for (_, path) in dirs.iter() {
            if crate::clock::now() >= deadline {
                cut = true;
                break;
            }
            if !enterable(path, home) {
                continue;
            }
            looked += 1;
            match signature_of(path) {
                Ok(markers) => found.push((path.clone(), markers)),
                Err(error) => {
                    unlistable(&mut failures, path, &error);
                }
            };
        }
    }
    if !cut {
        'second: for (_, path) in dirs.iter() {
            if !enterable(path, home) || fsx::is_avoided_entry(path) {
                continue;
            }
            let names = match fsx::list_dir(path) {
                Ok(names) => names,
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                    ) =>
                {
                    continue;
                }
                Err(_) => {
                    optional_limited = true;
                    continue;
                }
            };
            for name in names {
                if crate::clock::now() >= deadline {
                    cut = true;
                    break 'second;
                }
                if skipped(&name) || name == "PM-Experiments" || fsx::personal_or_cloud(&name) {
                    continue;
                }
                let child = path.join(&name);
                if fsx::is_avoided_entry(&child) || !enterable(&child, home) {
                    continue;
                }
                looked += 1;
                match signature_of(&child) {
                    Ok(markers) => found.push((child, markers)),
                    Err(_) => optional_limited = true,
                }
            }
        }
    }
    let limit = cut.then(|| {
        let seen = match dirs.len() {
            0 => None,
            seen => Some(seen.max(looked)),
        };
        (looked, seen)
    });
    let mut homes = SignatureHomes {
        limit,
        optional_limited: optional_limited || cut,
        failures,
        ..SignatureHomes::default()
    };
    let mut seen: HashSet<PathBuf> = HashSet::new();
    for (path, markers) in found {
        if seen.insert(realpath(&path)) {
            homes.keep(&path, markers);
        }
    }
    homes
}

pub(crate) fn known_homes(index: Option<&Path>) -> Vec<PathBuf> {
    let Some(index) = index else {
        return Vec::new();
    };
    let path = index.with_file_name(HOMES_MEMORY);
    let Some(bytes) = fsx::read_regular(&path, 1 << 20) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return Vec::new();
    };
    let mut homes: Vec<PathBuf> = Vec::new();
    let lists = value.as_object().into_iter().flat_map(|map| map.values());
    for name in lists.filter_map(Value::as_array).flatten().filter_map(Value::as_str) {
        let path = PathBuf::from(name);
        if !homes.contains(&path) {
            homes.push(path);
        }
    }
    homes
}

pub(crate) fn remember_homes(index: Option<&Path>, found: &SignatureHomes) {
    let Some(index) = index else {
        return;
    };
    let path = index.with_file_name(HOMES_MEMORY);
    if let Some(parent) = path.parent()
        && fs::create_dir_all(parent).is_err()
    {
        return;
    }
    let list = |homes: &[PathBuf]| homes.iter().map(|p| path_text(p)).collect::<Vec<String>>();
    let body = json!({
        "codex": list(&found.codex),
        "claude": list(&found.claude),
        "vibe": list(&found.vibe),
    });
    let Ok(bytes) = serde_json::to_vec(&body) else {
        return;
    };
    let temporary = path.with_extension(format!("tmp-{}", std::process::id()));
    if fs::write(&temporary, &bytes).is_err() {
        return;
    }
    let _ = fs::rename(&temporary, &path);
}

fn enterable(path: &Path, home: &Path) -> bool {
    if fsx::is_link(path) {
        return link_inside(path, home).is_some() && fsx::metadata(path).is_ok_and(|meta| meta.is_dir());
    }
    fsx::metadata(path).is_ok_and(|meta| meta.is_dir())
}

pub fn log_dirs(kind: &str, homes: &[PathBuf]) -> Vec<PathBuf> {
    let subs: &[&str] = if kind == "claude" {
        &["projects"]
    } else {
        &["sessions", "archived_sessions"]
    };
    homes
        .iter()
        .flat_map(|home| subs.iter().map(move |sub| home.join(sub)))
        .collect()
}

pub fn t3_root_origins(
    home: &Path,
    kind: &str,
    instances: &[T3Instance],
) -> (Vec<(PathBuf, &'static str)>, Vec<PathBuf>) {
    let mut homes = Vec::new();
    let mut failed: Vec<PathBuf> = Vec::new();
    let mut add_base = |base: PathBuf, homes: &mut Vec<PathBuf>| {
        let (dirs, unreadable) = fsx::child_dirs_checked(&base);
        if unreadable {
            failed.push(base);
        }
        homes.extend(dirs);
    };
    if kind == "claude" {
        add_base(home.join(".claude-t3"), &mut homes);
    } else {
        add_base(home.join(".codex-t3"), &mut homes);
        let managed = home.join(".t3").join("userdata").join("providers").join("codex");
        let (dirs, unreadable) = fsx::child_dirs_checked(&managed);
        if unreadable {
            failed.push(managed);
        }
        homes.extend(dirs.into_iter().map(|dir| dir.join("shadow")));
    }
    let (driver, keys): (&str, &[&str]) = if kind == "claude" {
        ("claudeAgent", &["homePath"])
    } else {
        ("codex", &["homePath", "shadowHomePath"])
    };
    for instance in instances.iter().filter(|i| i.driver == driver) {
        for key in keys {
            if let Some(path) = home_path(instance.config.get(*key), home) {
                homes.push(path);
            }
        }
    }
    (
        log_dirs(kind, &homes).into_iter().map(|p| (p, "t3_instance")).collect(),
        failed,
    )
}

pub struct RootPlan {
    pub defaults: Vec<(PathBuf, &'static str)>,
    pub others: Vec<(PathBuf, &'static str)>,
    pub limit: Option<(usize, Option<usize>)>,
    pub optional_limited: bool,
    pub failed_bases: Vec<PathBuf>,
    pub search_failures: Vec<(PathBuf, &'static str)>,
}

pub fn claude_roots(
    home: &Path,
    env: &Env,
    extra: &[PathBuf],
    instances: &[T3Instance],
    found: &SignatureHomes,
) -> RootPlan {
    let mut defaults = Vec::new();
    if let Some(dir) = env_dir(env, "CLAUDE_CONFIG_DIR", home) {
        defaults.push((dir.join("projects"), "env"));
    }
    defaults.push((home.join(".claude").join("projects"), "default"));
    let config = env_dir(env, "XDG_CONFIG_HOME", home).unwrap_or_else(|| home.join(".config"));
    defaults.push((config.join("claude").join("projects"), "default"));
    defaults.extend(extra.iter().map(|p| (p.clone(), "extra")));
    let (mut others, mut failed_bases) = t3_root_origins(home, "claude", instances);
    let instances_base = home.join(".ccs").join("instances");
    let (instance_homes, unreadable) = fsx::child_dirs_checked(&instances_base);
    if unreadable {
        failed_bases.push(instances_base);
    }
    others.extend(
        log_dirs("claude", &instance_homes)
            .into_iter()
            .map(|p| (p, "ccs_instance")),
    );
    others.extend(log_dirs("claude", &found.claude).into_iter().map(|p| (p, "signature")));
    RootPlan {
        defaults,
        others,
        limit: found.limit,
        optional_limited: found.optional_limited,
        failed_bases,
        search_failures: found.failures.clone(),
    }
}

pub fn codex_roots(
    home: &Path,
    env: &Env,
    extra: &[PathBuf],
    instances: &[T3Instance],
    found: &SignatureHomes,
) -> RootPlan {
    let mut homes: Vec<(PathBuf, &'static str)> = Vec::new();
    if let Some(dir) = env_dir(env, "CODEX_HOME", home) {
        homes.push((dir, "env"));
    }
    homes.push((home.join(".codex"), "default"));
    homes.extend(extra.iter().map(|p| (p.clone(), "extra")));
    let defaults = homes
        .iter()
        .flat_map(|(base, origin)| {
            log_dirs("codex", std::slice::from_ref(base))
                .into_iter()
                .map(move |p| (p, *origin))
        })
        .collect();
    let (mut others, mut failed_bases) = t3_root_origins(home, "codex", instances);
    let instances_base = home.join(".ccs").join("codex-instances");
    let (instance_homes, unreadable) = fsx::child_dirs_checked(&instances_base);
    if unreadable {
        failed_bases.push(instances_base);
    }
    others.extend(
        log_dirs("codex", &instance_homes)
            .into_iter()
            .map(|p| (p, "ccs_instance")),
    );
    others.extend(log_dirs("codex", &found.codex).into_iter().map(|p| (p, "signature")));
    RootPlan {
        defaults,
        others,
        limit: found.limit,
        optional_limited: found.optional_limited,
        failed_bases,
        search_failures: found.failures.clone(),
    }
}

pub fn instance_args(config: &Map<String, Value>) -> Vec<String> {
    match config.get("commandArgs").or_else(|| config.get("launchArgs")) {
        Some(Value::String(text)) => text.split_whitespace().take(64).map(str::to_string).collect(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .take(64)
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

fn arg_values(args: &[String], flag: &str) -> Vec<String> {
    let mut values = Vec::new();
    for (index, arg) in args.iter().enumerate() {
        if arg == flag {
            if let Some(next) = args.get(index + 1) {
                values.push(next.clone());
            }
        } else if let Some(rest) = arg.strip_prefix(&format!("{flag}=")) {
            values.push(rest.to_string());
        }
    }
    values
}

pub fn names_tool(config: &Map<String, Value>, word: &str) -> bool {
    let bounded = |text: &str| {
        let lower = text.to_lowercase();
        let bytes = lower.as_bytes();
        let sep = |b: u8| matches!(b, b'\\' | b'/' | b'.' | b'_' | b' ' | b'-');
        let mut start = 0;
        while let Some(found) = lower[start..].find(word) {
            let at = start + found;
            let before = at == 0 || sep(bytes[at - 1]);
            let mut end = at + word.len();
            while end < bytes.len() && bytes[end].is_ascii_alphanumeric() {
                end += 1;
            }
            let after = end == bytes.len() || sep(bytes[end]);
            if before && after {
                return true;
            }
            start = at + 1;
        }
        false
    };
    let mut texts: Vec<String> = ["commandPath", "registryAgentId", "agentId", "source"]
        .iter()
        .filter_map(|key| config.get(*key).and_then(Value::as_str).map(str::to_string))
        .collect();
    texts.extend(instance_args(config));
    texts.iter().any(|text| bounded(text))
}

pub fn omp_config_roots(home: &Path, instances: &[T3Instance]) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for instance in instances {
        if !matches!(instance.driver.as_str(), "acpRegistry" | "omp" | "pi") || !names_tool(&instance.config, "omp") {
            continue;
        }
        for value in arg_values(&instance_args(&instance.config), "--session-dir") {
            if let Some(path) = home_path(Some(&Value::String(value)), home) {
                roots.push(path);
            }
        }
    }
    roots
}

fn has_binary(home: &Path, env: &Env, names: &[&str]) -> bool {
    let mut dirs: Vec<PathBuf> = env
        .get("PATH")
        .map(|path| std::env::split_paths(path).collect())
        .unwrap_or_default();
    dirs.push(home.join(".local").join("bin"));
    let exts: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd", ".bat", ""]
    } else {
        &[""]
    };
    for name in names {
        for dir in &dirs {
            for ext in exts {
                let file = dir.join(format!("{name}{ext}"));
                if fsx::avoided(&file) {
                    continue;
                }
                if let Ok(meta) = fs::metadata(&file) {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        if meta.is_file() && meta.permissions().mode() & 0o111 != 0 {
                            return true;
                        }
                    }
                    #[cfg(not(unix))]
                    if meta.is_file() {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn tool_binaries(kind: &str) -> &'static [&'static str] {
    match kind {
        "antigravity" => &["agy", "antigravity"],
        "claude" => &["claude"],
        "codex" => &["codex"],
        "omp" => &["omp"],
        "muse" => &["muse"],
        "zcode" => &["zcode"],
        "cursor" => &["cursor-agent"],
        "devin" => &["devin"],
        "grok" => &["grok", "agent-host"],
        _ => &[],
    }
}

fn driver_enabled(instances: &[T3Instance], drivers: &[&str], word: Option<&str>) -> bool {
    instances
        .iter()
        .any(|i| i.enabled && drivers.contains(&i.driver.as_str()) && word.is_none_or(|w| names_tool(&i.config, w)))
}

pub fn installed_signals(home: &Path, env: &Env, kind: &str, instances: &[T3Instance]) -> Vec<&'static str> {
    let mut homes: Vec<PathBuf> = match kind {
        "claude" => vec![home.join(".claude"), home.join(".claude.json")],
        "codex" => vec![home.join(".codex")],
        "omp" => vec![home.join(".omp")],
        "muse" => vec![home.join(".local").join("share").join("muse")],
        "zcode" => vec![home.join(".zcode")],
        "antigravity" => AGY_DIRS.iter().map(|n| home.join(".gemini").join(n)).collect(),
        "cursor" => vec![home.join(".cursor")],
        "devin" => vec![
            home.join(".devin"),
            home.join(".config").join("devin"),
            crate::read::devin::database(home, env)
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default(),
        ],
        "grok" => vec![crate::read::grok::grok_home(home, env).0],
        _ => Vec::new(),
    };
    if kind == "claude"
        && let Some(dir) = env_dir(env, "CLAUDE_CONFIG_DIR", home)
    {
        homes.push(dir);
    }
    if kind == "codex"
        && let Some(dir) = env_dir(env, "CODEX_HOME", home)
    {
        homes.push(dir);
    }
    let binaries = tool_binaries(kind);
    let (drivers, word): (&[&str], Option<&str>) = match kind {
        "claude" => (&["claudeAgent"], None),
        "codex" => (&["codex"], None),
        "omp" => (&["acpRegistry", "omp"], Some("omp")),
        "muse" => (&["muse"], None),
        "zcode" => (&["acpRegistry", "zcode"], Some("zcode")),
        "antigravity" => (&["antigravity"], None),
        "cursor" => (&["cursor"], None),
        _ => (&[], None),
    };
    let mut signals = Vec::new();
    if homes.iter().any(|path| fsx::exists(path)) {
        signals.push("home");
    }
    if has_binary(home, env, binaries) {
        signals.push("binary");
    }
    if driver_enabled(instances, drivers, word) {
        signals.push("t3_instance");
    }
    signals
}

#[derive(Default)]
struct Listing {
    files: usize,
    newest: i64,
    cut: bool,
    passed_over: bool,
}

impl Listing {
    fn cut_short(self) -> Listing {
        Listing { cut: true, ..self }
    }
}

fn count_files(root: &Path, accept: &dyn Fn(&str) -> bool, deadline: Instant) -> Listing {
    let mut listing = Listing::default();
    let mut entries = 0usize;
    let mut pending = vec![(root.to_path_buf(), 0usize)];
    while let Some((directory, depth)) = pending.pop() {
        if crate::clock::now() >= deadline {
            return listing.cut_short();
        }
        if fsx::avoided(&directory) {
            listing.cut = true;
            continue;
        }
        let list = match fs::read_dir(&directory) {
            Ok(list) => list,
            Err(error) => {
                listing.cut |= error.kind() != std::io::ErrorKind::NotFound;
                continue;
            }
        };
        for entry in list {
            entries += 1;
            if entries > PRESENCE_MAX_ENTRIES {
                return listing.cut_short();
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    listing.cut |= error.kind() != std::io::ErrorKind::NotFound;
                    continue;
                }
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            let kind = match entry.file_type() {
                Ok(kind) => kind,
                Err(error) => {
                    listing.cut |= error.kind() != std::io::ErrorKind::NotFound;
                    continue;
                }
            };
            if kind.is_symlink() {
                listing.passed_over = true;
            } else if kind.is_dir() {
                if skipped(&name) {
                    listing.passed_over = true;
                } else if depth < PRESENCE_MAX_DEPTH {
                    pending.push((entry.path(), depth + 1));
                } else {
                    listing.cut = true;
                }
            } else if kind.is_file() && accept(&name) {
                listing.files += 1;
                match entry.metadata() {
                    Ok(meta) => listing.newest = listing.newest.max(util::mtime_ms(&meta)),
                    Err(error) => listing.cut |= error.kind() != std::io::ErrorKind::NotFound,
                }
            }
        }
    }
    listing
}

fn cursor_store(name: &str) -> bool {
    name == "store.db" || name == "store.db-wal"
}

pub fn cursor_chat_roots(home: &Path, env: &Env) -> Vec<PathBuf> {
    let config = env_dir(env, "XDG_CONFIG_HOME", home).unwrap_or_else(|| home.join(".config"));
    let mut roots = vec![
        home.join(".cursor/chats"),
        home.join(".cursor/acp-sessions"),
        config.join("cursor/chats"),
    ];
    roots.push(app_dir(home, env, "cursor").join("chats"));
    roots.sort();
    roots.dedup();
    roots
}

pub const FRESHNESS_CYCLE_MS: i64 = 5 * 60 * 1000;

pub fn freshness(
    newest_data: Option<i64>,
    newest_activity: Option<i64>,
    min_date: i64,
    activity_complete: bool,
) -> Value {
    let state = match (newest_data, newest_activity) {
        (Some(data), Some(activity)) if activity.saturating_sub(data) > FRESHNESS_CYCLE_MS => "stale",
        (None, Some(activity)) if activity >= min_date => "stale",
        (Some(_), _) if activity_complete => "current",
        _ => "unknown",
    };
    json!({"state": state, "newestDataMs": newest_data, "newestActivityMs": newest_activity, "activityComplete": activity_complete})
}

pub fn windows_data_dirs(env: &Env, name: &str) -> Vec<PathBuf> {
    ["LOCALAPPDATA", "APPDATA"]
        .iter()
        .filter_map(|variable| env.get(*variable))
        .map(|value| util::py_strip(value))
        .filter(|value| !value.is_empty())
        .map(|value| PathBuf::from(value).join(name))
        .collect()
}

fn app_dir(home: &Path, env: &Env, name: &str) -> PathBuf {
    if cfg!(windows) {
        env.get("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData").join("Roaming"))
            .join(name)
    } else if cfg!(target_os = "macos") {
        home.join("Library").join("Application Support").join(name)
    } else {
        env_dir(env, "XDG_CONFIG_HOME", home)
            .unwrap_or_else(|| home.join(".config"))
            .join(name)
    }
}

type Accept = Box<dyn Fn(&str) -> bool>;

struct Spec {
    tool: &'static str,
    dirs: Vec<(PathBuf, Accept)>,
    homes: Vec<PathBuf>,
    binaries: &'static [&'static str],
    drivers: &'static [&'static str],
    cause: &'static str,
}

pub fn presence(home: &Path, env: &Env, instances: &[T3Instance], budget: Duration) -> Map<String, Value> {
    let deadline = crate::clock::now() + budget;
    let data = env_dir(env, "XDG_DATA_HOME", home).unwrap_or_else(|| home.join(".local").join("share"));
    let win_opencode = windows_data_dirs(env, "opencode");
    let win_kiro = windows_data_dirs(env, "kiro-cli");
    let specs = vec![
        Spec {
            tool: "claude-desktop",
            dirs: vec![(
                app_dir(home, env, "Claude"),
                Box::new(|n: &str| n.ends_with(".log") || n.ends_with(".jsonl")),
            )],
            homes: vec![app_dir(home, env, "Claude")],
            binaries: &[],
            drivers: &[],
            cause: "no_reader_yet",
        },
        Spec {
            tool: "codex-app",
            dirs: vec![(
                app_dir(home, env, "Codex"),
                Box::new(|n: &str| n.ends_with(".log") || n.ends_with(".jsonl")),
            )],
            homes: vec![app_dir(home, env, "Codex")],
            binaries: &[],
            drivers: &[],
            cause: "no_reader_yet",
        },
        Spec {
            tool: "cursor-ide",
            dirs: vec![(
                app_dir(home, env, "Cursor"),
                Box::new(|n: &str| n.ends_with(".vscdb") || n.ends_with(".log")),
            )],
            homes: vec![app_dir(home, env, "Cursor")],
            binaries: &[],
            drivers: &[],
            cause: "no_reader_yet",
        },
        Spec {
            tool: "windsurf",
            dirs: vec![
                (
                    app_dir(home, env, "Windsurf"),
                    Box::new(|n: &str| n.ends_with(".vscdb") || n.ends_with(".log")),
                ),
                (
                    home.join(".codeium/windsurf"),
                    Box::new(|n: &str| n.ends_with(".pb") || n.ends_with(".json")),
                ),
            ],
            homes: vec![app_dir(home, env, "Windsurf"), home.join(".codeium/windsurf")],
            binaries: &["windsurf"],
            drivers: &[],
            cause: "no_reader_yet",
        },
        Spec {
            tool: "cursor",
            dirs: cursor_chat_roots(home, env)
                .into_iter()
                .map(|root| (root, Box::new(cursor_store) as Accept))
                .chain([
                    (
                        home.join(".cursor").join("projects"),
                        Box::new(|n: &str| cursor_store(n) || n.ends_with(".jsonl") || n.ends_with(".txt")) as Accept,
                    ),
                    (
                        app_dir(home, env, "Cursor").join("User").join("globalStorage"),
                        Box::new(|n: &str| n.starts_with("state.vscdb")) as Accept,
                    ),
                ])
                .collect(),
            homes: vec![home.join(".cursor"), app_dir(home, env, "Cursor")],
            binaries: &["cursor-agent"],
            drivers: &["cursor"],
            cause: "no_local_usage_records",
        },
        Spec {
            tool: "gemini-cli",
            dirs: vec![(
                home.join(".gemini").join("tmp"),
                Box::new(|n: &str| n.starts_with("session-") && (n.ends_with(".json") || n.ends_with(".jsonl"))),
            )],
            homes: vec![home.join(".gemini").join("tmp")],
            binaries: &["gemini"],
            drivers: &[],
            cause: "no_reader_yet",
        },
        Spec {
            tool: "opencode",
            dirs: vec![
                (
                    data.join("opencode").join("storage").join("message"),
                    Box::new(|n: &str| n.ends_with(".json")) as Accept,
                ),
                (data.join("opencode"), Box::new(|n: &str| n == "opencode.db") as Accept),
            ]
            .into_iter()
            .chain(win_opencode.iter().flat_map(|dir| {
                [
                    (
                        dir.join("storage").join("message"),
                        Box::new(|n: &str| n.ends_with(".json")) as Accept,
                    ),
                    (dir.clone(), Box::new(|n: &str| n == "opencode.db") as Accept),
                ]
            }))
            .collect(),
            homes: std::iter::once(data.join("opencode"))
                .chain(win_opencode.iter().cloned())
                .collect(),
            binaries: &["opencode"],
            drivers: &["opencode"],
            cause: "no_reader_yet",
        },
        Spec {
            tool: "qwen",
            dirs: vec![
                (
                    home.join(".qwen").join("usage"),
                    Box::new(|n: &str| n.ends_with(".jsonl")),
                ),
                (
                    home.join(".qwen").join("tmp"),
                    Box::new(|n: &str| n.ends_with(".json") || n.ends_with(".jsonl")),
                ),
            ],
            homes: vec![home.join(".qwen")],
            binaries: &["qwen"],
            drivers: &[],
            cause: "no_reader_yet",
        },
        Spec {
            tool: "kimi",
            dirs: vec![(
                home.join(".kimi"),
                Box::new(|n: &str| n.ends_with(".jsonl") || n.ends_with(".json")),
            )],
            homes: vec![home.join(".kimi")],
            binaries: &["kimi"],
            drivers: &[],
            cause: "no_reader_yet",
        },
        Spec {
            tool: "kiro",
            dirs: vec![
                (
                    home.join(".kiro"),
                    Box::new(|n: &str| n.ends_with(".jsonl") || n.ends_with(".json") || n.ends_with(".sqlite3"))
                        as Accept,
                ),
                (
                    data.join("kiro-cli"),
                    Box::new(|n: &str| n.ends_with(".sqlite3") || n.ends_with(".db")) as Accept,
                ),
            ]
            .into_iter()
            .chain(win_kiro.iter().map(|dir| {
                (
                    dir.clone(),
                    Box::new(|n: &str| n.ends_with(".sqlite3") || n.ends_with(".db")) as Accept,
                )
            }))
            .collect(),
            homes: std::iter::once(home.join(".kiro"))
                .chain(std::iter::once(data.join("kiro-cli")))
                .chain(win_kiro.iter().cloned())
                .collect(),
            binaries: &["kiro-cli"],
            drivers: &["kiro"],
            cause: "no_reader_yet",
        },
        Spec {
            tool: "pi",
            dirs: vec![(
                home.join(".pi").join("agent").join("sessions"),
                Box::new(|n: &str| n.ends_with(".jsonl")),
            )],
            homes: vec![home.join(".pi")],
            binaries: &["pi"],
            drivers: &["pi"],
            cause: "no_reader_yet",
        },
        Spec {
            tool: "fx",
            dirs: vec![],
            homes: vec![],
            binaries: &[],
            drivers: &["fx"],
            cause: "no_reader_yet",
        },
    ];
    let mut result = Map::new();
    for spec in specs {
        let mut signals = Vec::new();
        if spec.homes.iter().any(|path| fsx::exists(path)) {
            signals.push("home");
        }
        if !spec.binaries.is_empty() && has_binary(home, env, spec.binaries) {
            signals.push("binary");
        }
        if !spec.drivers.is_empty() && driver_enabled(instances, spec.drivers, None) {
            signals.push("t3_instance");
        }
        let (mut files, mut newest, mut cut) = (0usize, 0i64, false);
        let mut whole = !spec.dirs.is_empty();
        for (directory, accept) in &spec.dirs {
            if is_link(directory) {
                whole = false;
                continue;
            }
            if !is_dir(directory) {
                whole &= fsx::is_absent(directory);
                continue;
            }
            let listing = count_files(directory, accept.as_ref(), deadline);
            files += listing.files;
            newest = newest.max(listing.newest);
            cut |= listing.cut;
            whole &= !listing.cut && !listing.passed_over;
        }
        if signals.is_empty() && files == 0 {
            continue;
        }
        let mut entry = json!({
            "installed": true,
            "signals": signals,
            "cause": spec.cause,
            "counts": {"filesFound": files, "newestMtime": if newest > 0 { Value::from(newest) } else { Value::Null }},
        });
        if cut {
            entry["partial"] = Value::Bool(true);
        }
        if whole {
            entry["listingWhole"] = Value::Bool(true);
        }
        result.insert(spec.tool.to_string(), entry);
    }
    result
}

pub fn root_id(tool: &str, origin: &str, path: &Path, home: &Path) -> String {
    let text = format!("aac-root-v1:{tool}:{origin}:{}", tilde(path, home));
    util::sha256_hex(text.as_bytes())[..16].to_string()
}

pub fn tilde(path: &Path, home: &Path) -> String {
    let absolute = path_text(&util::abspath(path));
    let home_text = path_text(&util::abspath(home));
    let home_text = home_text.trim_end_matches(['\\', '/']);
    let (a, h) = if cfg!(windows) {
        (absolute.to_lowercase(), home_text.to_lowercase())
    } else {
        (absolute.clone(), home_text.to_string())
    };
    if a == h {
        return "~".to_string();
    }
    let sep = std::path::MAIN_SEPARATOR;
    if a.starts_with(&format!("{h}{sep}"))
        && let Some(rest) = absolute.get(home_text.len()..)
    {
        return format!("~{rest}");
    }
    absolute
}

pub fn discovery_kind(collector: &Collector, home: &Path, env: &Env, kind: &str, instances: &[T3Instance]) -> Value {
    let mut roots = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (path, origin) in collector.root_origins.get(kind).cloned().unwrap_or_default() {
        if let Some((state, cause)) = collector.root_failures.get(&(kind.to_string(), path.clone())) {
            if seen.insert(path.clone()) {
                roots.push(json!({
                    "root": root_id(kind, &origin, &path, home),
                    "origin": origin,
                    "state": state,
                    "cause": cause,
                    "counts": {"filesFound": 0, "newestMtime": Value::Null},
                }));
            }
            continue;
        }
        if collector.absent_roots.contains(&(kind.to_string(), path.clone())) {
            continue;
        }
        let real = realpath(&path);
        if !fsx::exists(&real) || !seen.insert(real.clone()) {
            continue;
        }
        let (files, newest) = collector
            .root_counts
            .get(&(kind.to_string(), real.clone()))
            .copied()
            .unwrap_or((0, 0));
        let mut entry = json!({
            "root": root_id(kind, &origin, &path, home),
            "origin": origin,
            "state": if files > 0 { "ok" } else { "installed_no_logs" },
            "counts": {"filesFound": files, "newestMtime": if newest > 0 { Value::from(newest) } else { Value::Null }},
        });
        if let Some(account) = collector.root_accounts.get(&(kind.to_string(), path.clone())) {
            entry["account"] = Value::from(account.clone());
        }
        roots.push(entry);
        if roots.len() >= 64 {
            break;
        }
    }
    let failed = collector.read_failures.get(kind);
    let settled: Vec<&crate::prior::PriorPrint> = settled_prints(collector, kind).collect();
    let pending = collector.pending.get(kind);
    let fresh = collector.fresh.get(kind);
    let found = pending.map_or(0, |m| {
        m.keys()
            .filter(|k| !failed.is_some_and(|f| f.contains(*k)) && !fresh.is_some_and(|f| f.contains_key(*k)))
            .count()
    }) + fresh.map_or(0, |m| {
        m.iter()
            .filter(|(k, p)| !p.session_rebound && !failed.is_some_and(|f| f.contains(*k)))
            .count()
    }) + failed.map_or(0, |s| s.len())
        + settled.len();
    let newest = roots.iter().filter_map(|r| r["counts"]["newestMtime"].as_i64()).max();
    let newest_data = collector
        .fresh
        .get(kind)
        .into_iter()
        .flat_map(|prints| prints.values().filter_map(|p| p.newest_usage_ms))
        .chain(settled.iter().filter_map(|p| p.newest_usage_ms()))
        .max();
    let activity = newest_data;
    let unread_usage = collector
        .fresh
        .get(kind)
        .is_some_and(|prints| prints.values().any(|p| p.unread_usage == Some(true)))
        || settled_flag(collector, kind, "unreadUsage");
    let wal_unread = collector.kind_wal_unread.contains(kind) || (kind == "zcode" && collector.wal_unread);
    let mut activity_limited = collector.usage_partial.contains(kind) || unread_usage || wal_unread;
    let mut unmeasured_files = 0usize;
    if kind == "cursor" {
        let deadline = collector
            .deadline()
            .min(crate::clock::now() + Duration::from_millis(750));
        for root in cursor_chat_roots(home, env) {
            let listing = count_files(&root, &cursor_store, deadline);
            activity_limited |= listing.cut;
            unmeasured_files += listing.files;
        }
    }
    let signals = installed_signals(home, env, kind, instances);
    let coverage = freshness(newest_data, activity, collector.min_date_ms, !activity_limited);
    let mut discovered = json!({
        "installed": !roots.is_empty() || !signals.is_empty(),
        "signals": signals,
        "freshness": coverage,
        "unmeasuredFiles": unmeasured_files,
        "roots": roots,
        "counts": {
            "roots": roots.len(),
            "filesFound": found,
            "filesRead": collector.fresh.get(kind).map_or(0, |m| m.len()) + settled.len(),
            "filesFailed": collector.read_failures.get(kind).map_or(0, |s| s.len()),
            "newestMtime": newest.map(Value::from).unwrap_or(Value::Null),
        },
    });
    if unread_usage {
        discovered["unreadUsage"] = Value::Bool(true);
    }
    if collector.estimated_clocks.contains(kind)
        || collector
            .fresh
            .get(kind)
            .is_some_and(|prints| prints.values().any(|p| p.estimated_clock == Some(true)))
        || settled_flag(collector, kind, "estimatedClock")
    {
        discovered["estimatedClock"] = Value::Bool(true);
    }
    discovered
}

fn settled_prints<'a>(
    collector: &'a Collector,
    kind: &'a str,
) -> impl Iterator<Item = &'a crate::prior::PriorPrint> + 'a {
    let pending = collector.pending.get(kind);
    let fresh = collector.fresh.get(kind);
    let failed = collector.read_failures.get(kind);
    let has_overlays = pending.is_some_and(|p| !p.is_empty())
        || fresh.is_some_and(|f| !f.is_empty())
        || failed.is_some_and(|f| !f.is_empty());
    collector
        .settled
        .get(kind)
        .into_iter()
        .flat_map(|prints| prints.keys())
        .filter(move |key| {
            if !has_overlays {
                return true;
            }
            let text = key.to_hex_string();
            !pending.is_some_and(|p| p.contains_key(&text))
                && !fresh.is_some_and(|f| f.contains_key(&text))
                && !failed.is_some_and(|f| f.contains(&text))
        })
        .filter_map(move |key| collector.prior_print_hash(kind, key))
}

pub fn settled_flag(collector: &Collector, kind: &str, flag: &str) -> bool {
    settled_prints(collector, kind).any(|print| match flag {
        "unreadUsage" => print.unread_usage(),
        "estimatedClock" => print.estimated_clock(),
        _ => false,
    })
}

pub const EXPERIMENT_MAX_DEPTH: usize = 4;
pub const EXPERIMENT_MAX_ENTRIES: usize = 20_000;
pub const EXPERIMENT_MAX_ROOTS: usize = 64;
const EXPERIMENT_KINDS: [&str; 4] = ["codex", "claude", "omp", "muse"];

pub(crate) fn holds_logs(kind: &str, dir: &Path) -> (bool, bool) {
    if fsx::exists(&dir.join(".git")) {
        return (false, false);
    }
    let mut pending = vec![(dir.to_path_buf(), 0usize)];
    let mut seen = 0usize;
    let mut failed = false;
    while let Some((folder, depth)) = pending.pop() {
        let names = match fsx::list_dir(&folder) {
            Ok(names) => names,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                failed = true;
                continue;
            }
        };
        for name in names {
            seen += 1;
            if seen > 400 {
                return (true, failed);
            }
            let path = folder.join(&name);
            if fsx::is_link(&path) {
                continue;
            }
            let meta = match fsx::metadata(&path) {
                Ok(meta) => meta,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => {
                    failed = true;
                    continue;
                }
            };
            if meta.is_dir() {
                if !fsx::skipped(&name) {
                    if fsx::exists(&path.join(".git")) {
                        continue;
                    }
                    if depth >= 3 {
                        return (true, failed);
                    }
                    pending.push((path, depth + 1));
                }
                continue;
            }
            let log = match kind {
                "codex" => name.starts_with("rollout-") && (name.ends_with(".jsonl") || name.ends_with(".jsonl.zst")),
                "omp" => name.ends_with(".jsonl") && name.contains('_'),
                "muse" => name == "session.jsonl",
                _ => name.ends_with(".jsonl"),
            };
            if log && meta.is_file() {
                return (true, failed);
            }
        }
    }
    (false, failed)
}

pub struct ExperimentRoots {
    pub optional_limited: bool,
    pub found: HashMap<&'static str, Vec<PathBuf>>,
    pub limits: HashMap<&'static str, (usize, Option<usize>)>,
    pub failed: HashMap<&'static str, Vec<PathBuf>>,
}

fn experiment_kind_of(folder: &Path) -> Option<&'static str> {
    let name = folder.file_name()?.to_str()?;
    EXPERIMENT_KINDS.iter().copied().find(|kind| *kind == name)
}

const HOME_FOLDER_DEPTH: usize = 1;

fn unlistable_experiment_folder(result: &mut ExperimentRoots, folder: &Path, depth: usize) {
    let kind = experiment_kind_of(folder).filter(|_| depth >= HOME_FOLDER_DEPTH);
    if let Some(kind) = kind {
        result.failed.entry(kind).or_default().push(folder.to_path_buf());
    }
    if kind.is_none() || depth == HOME_FOLDER_DEPTH {
        result.optional_limited = true;
    }
}

pub fn experiment_roots(home: &Path, budget: Duration) -> ExperimentRoots {
    let deadline = crate::clock::now() + budget;
    let mut result = ExperimentRoots {
        optional_limited: false,
        found: HashMap::new(),
        limits: HashMap::new(),
        failed: HashMap::new(),
    };
    let mut seen: HashMap<&'static str, usize> = HashMap::new();
    let mut entries = 0usize;
    let mut pending: Vec<(PathBuf, usize)> = vec![(home.to_path_buf(), 0)];
    let mut cut = false;
    'walk: while let Some((folder, depth)) = pending.pop() {
        if crate::clock::now() >= deadline || entries >= EXPERIMENT_MAX_ENTRIES {
            cut = true;
            break;
        }
        if depth > 0 && fsx::exists(&folder.join(".git")) {
            continue;
        }
        let names = match fsx::list_dir(&folder) {
            Ok(names) => names,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                unlistable_experiment_folder(&mut result, &folder, depth);
                continue;
            }
        };
        for name in names {
            entries += 1;
            if entries >= EXPERIMENT_MAX_ENTRIES {
                cut = true;
                break 'walk;
            }
            if name.starts_with('.')
                || fsx::skipped(&name)
                || name == "node_modules"
                || name == "PM-Experiments"
                || fsx::personal_or_cloud(&name)
            {
                continue;
            }
            let path = folder.join(&name);
            if fsx::is_link(&path) {
                continue;
            }
            match fsx::metadata(&path) {
                Ok(meta) if meta.is_dir() => {}
                Ok(_) => continue,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => {
                    unlistable_experiment_folder(&mut result, &path, depth + 1);
                    continue;
                }
            }
            if depth >= 1
                && let Some(kind) = EXPERIMENT_KINDS.iter().find(|k| **k == name)
            {
                let (holds, failed) = holds_logs(kind, &path);
                if failed {
                    result.failed.entry(kind).or_default().push(path.clone());
                }
                if holds {
                    let count = seen.entry(kind).or_default();
                    *count += 1;
                    if *count <= EXPERIMENT_MAX_ROOTS {
                        result.found.entry(kind).or_default().push(path);
                    }
                }
                continue;
            }
            if depth + 1 < EXPERIMENT_MAX_DEPTH {
                pending.push((path, depth + 1));
            }
        }
    }
    for kind in EXPERIMENT_KINDS {
        let count = seen.get(kind).copied().unwrap_or(0);
        if count > EXPERIMENT_MAX_ROOTS {
            result.limits.insert(kind, (EXPERIMENT_MAX_ROOTS, Some(count)));
        }
    }
    result.optional_limited |= cut;
    result
}

pub fn experiment_roots_indexed(home: &Path, cache: &Path, budget: Duration, max_entries: usize) -> ExperimentRoots {
    crate::scan_index::walk(home, cache, budget, max_entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_signature_search_stops_at_its_deadline() {
        let home = tempfile::tempdir().unwrap();
        let codex = home.path().join(".codex");
        std::fs::create_dir_all(codex.join("sessions")).unwrap();
        std::fs::write(codex.join("config.toml"), "").unwrap();
        let found = signature_homes_checked(home.path(), &[], Instant::now() - Duration::from_secs(1));
        assert!(found.codex.is_empty(), "{:?}", found.codex);
        assert_eq!(
            found.limit,
            Some((0, None)),
            "a cut before the folders are listed says how many it found: none known"
        );
        let found = signature_homes(home.path());
        assert_eq!(found.codex, vec![codex]);
        assert_eq!(found.limit, None);
    }

    #[test]
    fn a_cut_search_still_asks_the_homes_it_knew_and_names_the_cut() {
        let home = tempfile::tempdir().unwrap();
        let memory = tempfile::tempdir().unwrap();
        let deep = home.path().join(".cache/tool-0001");
        std::fs::create_dir_all(deep.join("sessions")).unwrap();
        std::fs::write(deep.join("config.toml"), "").unwrap();
        let index = memory.path().join("analytics-index");
        let whole = signature_homes(home.path());
        assert_eq!(whole.codex, vec![deep.clone()]);
        remember_homes(Some(&index), &whole);
        let known = known_homes(Some(&index));
        assert_eq!(known, vec![deep.clone()], "the whole read leaves its homes");
        let cut = signature_homes_checked(home.path(), &known, Instant::now() - Duration::from_secs(1));
        assert_eq!(cut.codex, vec![deep], "a cut search still asks the homes it knew");
        assert!(cut.limit.is_some(), "the cut names itself");
        assert!(known_homes(None).is_empty(), "no index, nothing remembered");
    }
}
