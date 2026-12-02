//! Native artifact building, source fingerprints and trusted catalog verification.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
};
/// Build command result.
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
/// Supported native targets, in the original staging order.
pub const TARGETS: &[&str] = &[
    "x86_64-unknown-linux-gnu",
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "x86_64-pc-windows-msvc",
];
/// Production crates whose sources form the agent fingerprint closure.
pub(crate) const CRATES: &[&str] = &[
    "crates/aac-agent",
    "crates/aac-core",
    "crates/aac-files",
    "crates/aac-num",
    "crates/aac-protocol",
    "crates/aac-providers",
    "crates/aac-presentation",
    "crates/aac-status",
    "native/aac-usage",
];
/// Shared files embedded into the agent fingerprint closure.
pub(crate) const EMBEDDED: &[&str] = &[
    "config/private-files.json",
    "config/tables/providers.json",
    "config/tables/tools.json",
    "config/tables/hosts.json",
    "config/tables/antigravity-columns.json",
    "config/tables/agent-transport-policy.json",
    "web-dashboard/public/computers.json",
    "native/shared/secret_policy.rs",
    "tests/spec/wire-words.json",
];
/// SHA-256 in lowercase hex.
pub fn sha(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}
/// Encode digest bytes as lowercase hex.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
/// Read JSON from disk.
pub fn read_json(path: &Path) -> Result<Value> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}
/// Write indented JSON with a trailing newline.
pub fn write_json(path: &Path, value: &Value) -> Result<()> {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p)?;
    }
    fs::write(path, format!("{}\n", serde_json::to_string_pretty(value)?))?;
    Ok(())
}
/// Set a packaged file's Unix mode.
pub fn mode(path: &Path, bits: u32) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(bits))?;
    }
    #[cfg(not(unix))]
    {
        let _ = (path, bits);
    }
    Ok(())
}
/// Execute a command and reject failed exit codes.
pub fn execute(command: &mut Command) -> Result<()> {
    let status = command.status()?;
    if !status.success() {
        return Err(format!("Command failed with {status}").into());
    }
    Ok(())
}
fn walk(root: &Path, relative: &str, files: &mut Vec<String>) -> Result<()> {
    for e in fs::read_dir(root.join(relative))? {
        let e = e?;
        let child = format!("{relative}/{}", e.file_name().to_string_lossy());
        if e.file_type()?.is_dir() {
            walk(root, &child, files)?
        } else {
            files.push(child)
        }
    }
    Ok(())
}
/// Kind of independently staged binary.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// Remote host agent.
    Agent,
    /// Usage scanner.
    Usage,
    /// Local Cursor account reader.
    Cursor,
}
impl Kind {
    /// Binary stem.
    pub fn name(self) -> &'static str {
        match self {
            Self::Agent => "aac-agent",
            Self::Usage => "aac-usage-scan",
            Self::Cursor => "aac-cursor-account",
        }
    }
    /// Crate path relative to the workspace.
    pub fn crate_dir(self) -> &'static str {
        match self {
            Self::Agent => "crates/aac-agent",
            Self::Usage => "native/aac-usage",
            Self::Cursor => "native/aac-cursor-account",
        }
    }
    /// Output path relative to workspace.
    pub fn dist(self) -> &'static str {
        match self {
            Self::Agent => "dist/agent",
            Self::Usage => "dist/native/aac-usage",
            Self::Cursor => "dist/native/aac-cursor-account",
        }
    }
    /// Target-dependent binary name.
    pub fn binary(self, target: &str) -> String {
        format!(
            "{}{}",
            self.name(),
            if target.ends_with("windows-msvc") {
                ".exe"
            } else {
                ""
            }
        )
    }
    /// The kind whose staged folder holds a checkout-relative path, if any.
    pub fn of_dist(relative: &str) -> Option<Kind> {
        [Self::Agent, Self::Usage, Self::Cursor]
            .into_iter()
            .find(|kind| {
                relative
                    .strip_prefix(kind.dist())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            })
    }
}

/// One file a staged scanner manifest lists.
pub struct Listed {
    /// SHA-256 the manifest records.
    pub sha256: String,
    /// Byte length the manifest records.
    pub size: u64,
}

/// Files the staged scanner manifests list, keyed by their path inside the checkout. A folder an
/// earlier build left behind has no entry here, so staging never copies it.
pub fn listed_files(root: &Path) -> Result<BTreeMap<String, Listed>> {
    let mut listed = BTreeMap::new();
    for kind in [Kind::Agent, Kind::Usage, Kind::Cursor] {
        let manifest = root.join(kind.dist()).join("manifest.json");
        if !manifest.is_file() {
            continue;
        }
        let document = read_json(&manifest)?;
        let empty = serde_json::Map::new();
        for entry in document["targets"].as_object().unwrap_or(&empty).values() {
            let (Some(file), Some(sha256)) = (entry["file"].as_str(), entry["sha256"].as_str())
            else {
                continue;
            };
            listed.insert(
                format!("{}/{file}", kind.dist()),
                Listed {
                    sha256: sha256.to_owned(),
                    size: entry["size"].as_u64().unwrap_or_default(),
                },
            );
        }
    }
    Ok(listed)
}
struct LockPackage {
    name: String,
    version: String,
    source: String,
    checksum: String,
    dependencies: Vec<String>,
}

fn parse_cargo_lock_packages(normalized: &str) -> Vec<LockPackage> {
    let mut packages = Vec::new();
    let mut in_deps = false;
    let mut active = false;
    for raw in normalized.split('\n') {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "[[package]]" {
            packages.push(LockPackage {
                name: String::new(),
                version: String::new(),
                source: String::new(),
                checksum: String::new(),
                dependencies: Vec::new(),
            });
            active = true;
            in_deps = false;
            continue;
        }
        if line.starts_with('[') {
            active = false;
            in_deps = false;
            continue;
        }
        if !active {
            continue;
        }
        let Some(current) = packages.last_mut() else {
            continue;
        };
        if in_deps {
            if line.starts_with(']') {
                in_deps = false;
                continue;
            }
            if let Some(rest) = line.strip_prefix('"')
                && let Some(end) = rest.find('"')
            {
                current.dependencies.push(rest[..end].to_owned());
            }
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            let key = key.trim();
            let value = value.trim();
            if let Some(quoted) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"'))
                && !quoted.contains('"')
            {
                match key {
                    "name" => current.name = quoted.to_owned(),
                    "version" => current.version = quoted.to_owned(),
                    "source" => current.source = quoted.to_owned(),
                    "checksum" => current.checksum = quoted.to_owned(),
                    _ => {}
                }
                continue;
            }
            if key == "dependencies" && value.starts_with('[') {
                if value.contains(']') {
                    let mut rest = value;
                    while let Some(open) = rest.find('"') {
                        let tail = &rest[open + 1..];
                        let Some(close) = tail.find('"') else {
                            break;
                        };
                        current.dependencies.push(tail[..close].to_owned());
                        rest = &tail[close + 1..];
                    }
                } else {
                    in_deps = true;
                }
            }
        }
    }
    packages
}

/// Canonical dependency subgraph of `aac-agent` extracted from workspace `Cargo.lock`.
///
/// Rule for preserving the agent lock fingerprint:
/// - Normalize CRLF to LF and parse every `[[package]]` entry (`name`, `version`, `source`,
///   `checksum`, `dependencies`).
/// - Start from the workspace root package `name = "aac-agent"` (`source = ""`). If absent
///   (e.g. a synthetic stub lockfile in fixture tests), fail closed by returning the raw
///   normalized `Cargo.lock`.
/// - Traverse transitive `dependencies` across all target platforms listed in `Cargo.lock`
///   (Linux, macOS, Windows), keeping the hash deterministic across machines regardless of host OS.
/// - Workspace/path packages (`source == ""`) are included only when their name is in `CRATES`
///   (the agent's production workspace closure), so dev-only workspace crates (`aac-config`,
///   `aac-transport`) and unrelated workspace crates (`aac-http`, `aac-views`, `aac-xtask`, etc.)
///   do not invalidate the agent hash.
/// - Each resolved dependency edge is serialized by its target's canonical `(name, version, source)`
///   triple rather than its raw `Cargo.lock` spelling (`"foo"` vs `"foo 1.0.0"`), so adding another
///   version of a shared crate to an unrelated workspace member does not perturb the agent hash.
pub fn agent_lock_subgraph(lock_text: &str) -> String {
    let normalized = lock_text.replace("\r\n", "\n");
    let packages = parse_cargo_lock_packages(&normalized);
    let mut by_name: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (idx, pkg) in packages.iter().enumerate() {
        by_name.entry(pkg.name.as_str()).or_default().push(idx);
    }
    let crate_names: BTreeSet<&str> = CRATES.iter().filter_map(|c| c.rsplit('/').next()).collect();
    let roots: Vec<usize> = by_name
        .get("aac-agent")
        .into_iter()
        .flatten()
        .copied()
        .filter(|&i| packages[i].source.is_empty())
        .collect();
    if roots.len() != 1 {
        return normalized;
    }

    let pkg_key = |pkg: &LockPackage| format!("{}\0{}\0{}", pkg.name, pkg.version, pkg.source);
    let resolve_dep = |spec: &str| -> Vec<usize> {
        let (name, version, source) = match spec.split_once(' ') {
            None => (spec, None, None),
            Some((name, rest)) => match rest.split_once(' ') {
                None => (name, Some(rest), None),
                Some((ver, src)) => (
                    name,
                    Some(ver),
                    Some(src.trim_start_matches('(').trim_end_matches(')')),
                ),
            },
        };
        by_name
            .get(name)
            .into_iter()
            .flatten()
            .copied()
            .filter(|&i| {
                version.is_none_or(|v| packages[i].version == v)
                    && source.is_none_or(|s| packages[i].source == s)
            })
            .collect()
    };

    let mut visited: BTreeMap<String, (usize, BTreeSet<String>, BTreeSet<String>)> =
        BTreeMap::new();
    let mut stack = vec![roots[0]];
    while let Some(idx) = stack.pop() {
        let pkg = &packages[idx];
        let key = pkg_key(pkg);
        if visited.contains_key(&key) {
            continue;
        }
        let mut deps = BTreeSet::new();
        let mut unresolved = BTreeSet::new();
        for spec in &pkg.dependencies {
            let matches = resolve_dep(spec);
            if matches.len() != 1 {
                unresolved.insert(format!("unresolved\t{spec}"));
                continue;
            }
            let target_idx = matches[0];
            let target = &packages[target_idx];
            if target.source.is_empty() && !crate_names.contains(target.name.as_str()) {
                continue;
            }
            deps.insert(format!(
                "dep\t{}\t{}\t{}",
                target.name, target.version, target.source
            ));
            stack.push(target_idx);
        }
        visited.insert(key, (idx, deps, unresolved));
    }

    let mut lines = Vec::new();
    for (idx, deps, unresolved) in visited.values() {
        let pkg = &packages[*idx];
        lines.push(format!(
            "package\t{}\t{}\t{}\t{}",
            pkg.name, pkg.version, pkg.source, pkg.checksum
        ));
        lines.extend(deps.iter().cloned());
        lines.extend(unresolved.iter().cloned());
    }
    format!("{}\n", lines.join("\n"))
}

/// Preserve the JavaScript path+NUL+LF-normalized-source+NUL fingerprint algorithm.
/// For `Kind::Agent`, `Cargo.lock` hashes only `agent_lock_subgraph` so unrelated workspace lock
/// edits do not invalidate the agent artifacts.
pub fn source_hash(root: &Path, kind: Kind) -> Result<String> {
    let base = if kind == Kind::Agent {
        root.to_path_buf()
    } else {
        root.join(kind.crate_dir())
    };
    let mut files: Vec<String> = [
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        ".cargo/config.toml",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if kind == Kind::Agent {
        for c in CRATES {
            for e in fs::read_dir(root.join(c))? {
                let e = e?;
                let name = e.file_name().to_string_lossy().into_owned();
                let rel = format!("{c}/{name}");
                if e.file_type()?.is_dir() {
                    if name == "src" {
                        walk(root, &rel, &mut files)?
                    }
                } else {
                    files.push(rel)
                }
            }
        }
        files.extend(EMBEDDED.iter().map(|s| s.to_string()));
    } else {
        walk(&base, "src", &mut files)?;
        if kind == Kind::Cursor {
            for dep in ["aac-files", "aac-core", "aac-num"] {
                files.push(format!("../../crates/{dep}/Cargo.toml"));
                walk(&base, &format!("../../crates/{dep}/src"), &mut files)?
            }
        }
    }
    files.sort();
    let mut hash = Sha256::new();
    for rel in files {
        let path = base.join(&rel);
        if kind == Kind::Agent && !path.exists() {
            continue;
        }
        hash.update(rel.as_bytes());
        hash.update([0]);
        let bytes = fs::read(path)?;
        let raw = String::from_utf8_lossy(&bytes);
        let content = if kind == Kind::Agent && rel == "Cargo.lock" {
            agent_lock_subgraph(&raw)
        } else {
            raw.replace("\r\n", "\n")
        };
        hash.update(content.as_bytes());
        hash.update([0]);
    }
    Ok(hex(&hash.finalize()))
}
/// Current version inherited by the agent or declared by a native crate.
pub fn version(root: &Path, kind: Kind) -> Result<Value> {
    let path = if kind == Kind::Agent {
        root.join("Cargo.toml")
    } else {
        root.join(kind.crate_dir()).join("Cargo.toml")
    };
    let source = fs::read_to_string(path)?;
    // Keep the script's null result when its canonical version declaration is absent.
    let pattern = if kind == Kind::Agent {
        r#"(?ms)\[workspace\.package\].*?^version = "([^"]+)""#
    } else {
        r#"(?m)^version = "([^"]+)""#
    };
    let regex = regex::Regex::new(pattern)?;
    Ok(regex
        .captures(&source)
        .map(|c| json!(&c[1]))
        .unwrap_or(Value::Null))
}

fn protocol(root: &Path) -> Result<Value> {
    let s = fs::read_to_string(root.join("native/aac-usage/src/protocol.rs"))?;
    let re = regex::Regex::new(r"(?m)^pub const PROTOCOL: u64 = ([0-9]+);$")?;
    Ok(json!(
        re.captures(&s).ok_or("Missing scanner protocol")?[1].parse::<u64>()?
    ))
}
/// Stage only binaries whose note matches their current source and bytes.
pub fn copy_only(root: &Path, kind: Kind) -> Result<Value> {
    let current = source_hash(root, kind)?;
    let mut targets = serde_json::Map::new();
    let mut wire = if kind == Kind::Usage {
        protocol(root)?
    } else {
        Value::Null
    };
    for target in TARGETS {
        let binary = kind.binary(target);
        let file = root
            .join(kind.crate_dir())
            .join("prebuilt")
            .join(target)
            .join(&binary);
        if !file.exists() {
            continue;
        }
        let note = read_json(&file.with_file_name(format!("{binary}.json"))).unwrap_or(Value::Null);
        if note["sourceSha256"] != current || note["sha256"] != sha(&fs::read(&file)?) {
            eprintln!(
                "[!] {target} {} was built from other sources; it is not shipped.",
                match kind {
                    Kind::Agent => "agent",
                    Kind::Usage => "scanner",
                    Kind::Cursor => "Cursor account reader",
                }
            );
            continue;
        }
        if (kind == Kind::Usage || !wire.is_null()) && note["protocol"] != wire {
            eprintln!(
                "[!] {target} {} speaks protocol {}; it is not shipped.",
                match kind {
                    Kind::Agent => "agent",
                    Kind::Usage => "scanner",
                    Kind::Cursor => "Cursor account reader",
                },
                note["protocol"]
            );
            continue;
        }
        wire = note["protocol"].clone();
        let out = root.join(kind.dist()).join(target);
        fs::create_dir_all(&out)?;
        fs::copy(&file, out.join(&binary))?;
        mode(&out.join(&binary), 0o755)?;
        targets.insert(target.to_string(),json!({"file":format!("{target}/{binary}"),"sha256":note["sha256"],"size":note["size"]}));
    }
    let manifest = json!({"name":kind.name(),"version":version(root,kind)?,"protocol":wire,"sourceSha256":current,"targets":targets});
    write_json(&root.join(kind.dist()).join("manifest.json"), &manifest)?;
    if targets.is_empty() {
        println!(
            "{}",
            match kind {
                Kind::Agent =>
                    "[i] No host agent built from these sources: every computer keeps the labelled helper.",
                Kind::Usage => "[i] No usage-log scanner built from these sources.",
                Kind::Cursor =>
                    "[i] No Cursor account reader built from these sources: the Cursor account is not read (Analytics says so).",
            }
        );
    } else {
        println!(
            "[OK] {} for {} copied into {}/",
            match kind {
                Kind::Agent => "Host agent",
                Kind::Usage => "Usage-log scanner",
                Kind::Cursor => "Cursor account reader",
            },
            targets.keys().cloned().collect::<Vec<_>>().join(", "),
            kind.dist()
        );
    }
    Ok(manifest)
}
/// Verify staged bytes and the agent catalog pins. Missing catalog targets stay explicit.
pub fn verify_dist(root: &Path, kind: Kind, dir: &Path) -> Result<Value> {
    let path = dir.join("manifest.json");
    if !path.exists() {
        return Ok(if kind == Kind::Agent {
            json!({"present":false,"targets":[],"missing":[]})
        } else {
            json!({"present":false,"targets":[]})
        });
    }
    let manifest = read_json(&path)?;
    if kind == Kind::Agent && manifest["name"] != "aac-agent" {
        return Err("Not an agent manifest.".into());
    }
    let empty = serde_json::Map::new();
    let targets = manifest["targets"].as_object().unwrap_or(&empty);
    for (target, entry) in targets {
        if !TARGETS.contains(&target.as_str()) {
            return Err(format!("Unknown {} target {target}.", kind.name()).into());
        }
        let expected = format!("{target}/{}", kind.binary(target));
        let rel = entry["file"].as_str().ok_or("Missing artifact file")?;
        if rel != expected {
            return Err("Artifact path does not match target".into());
        }
        let file = dir.join(rel);
        if !file.is_file()
            || sha(&fs::read(&file)?) != entry["sha256"]
            || json!(fs::metadata(&file)?.len()) != entry["size"]
        {
            return Err(
                format!("The {target} {} does not match its manifest.", kind.name()).into(),
            );
        }
    }
    let mut missing = Vec::new();
    if kind == Kind::Agent {
        let catalog = read_json(&root.join("config/agent-artifacts.json"))?;
        if let Some(entries) = catalog["artifacts"].as_array() {
            for pin in entries {
                let Some(rel) = pin["file"]
                    .as_str()
                    .and_then(|s| s.strip_prefix("dist/agent/"))
                else {
                    continue;
                };
                let target = pin["target"].as_str().ok_or("Missing pin target")?;
                let entry = targets.get(target).unwrap_or(&Value::Null);
                let file = dir.join(rel);
                if entry.is_null() || entry["file"] != rel || !file.exists() {
                    missing.push(target.to_string());
                    continue;
                }
                if entry["sha256"] != pin["sha256"]
                    || sha(&fs::read(file)?) != pin["sha256"]
                    || pin["version"] != manifest["version"]
                {
                    return Err(format!(
                        "The {target} agent does not match its trusted catalog pin."
                    )
                    .into());
                }
            }
        }
        Ok(json!({"present":true,"targets":targets.keys().collect::<Vec<_>>(),"missing":missing}))
    } else {
        Ok(json!({"present":true,"targets":targets.keys().collect::<Vec<_>>()}))
    }
}
/// Target for the current operating system and architecture.
pub fn local_target() -> Result<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Ok(TARGETS[0]),
        ("macos", "aarch64") => Ok(TARGETS[1]),
        ("macos", "x86_64") => Ok(TARGETS[2]),
        ("windows", "x86_64") => Ok(TARGETS[3]),
        _ => Err("Unsupported native target".into()),
    }
}
/// Run a binary's offline version probe, bounded to ten seconds.
pub fn version_of(file: &Path) -> Result<Value> {
    use std::{
        io::Read,
        thread,
        time::{Duration, Instant},
    };
    let mut child = Command::new(file)
        .arg("--version")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    let out = child.stdout.take().ok_or("Missing version pipe")?;
    let reader = thread::spawn(move || {
        let mut b = Vec::new();
        out.take(1024 * 1024).read_to_end(&mut b).map(|_| b)
    });
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                return Err("Version probe failed".into());
            }
            break;
        }
        if start.elapsed() > Duration::from_secs(10) {
            child.kill()?;
            child.wait()?;
            return Err("Version probe timed out".into());
        }
        thread::sleep(Duration::from_millis(10));
    }
    Ok(serde_json::from_slice(
        &reader.join().map_err(|_| "Version reader failed")??,
    )?)
}
/// The staged local scanner, proved before anything runs it: the manifest names this target's own
/// file, the file resolves inside the staged folder, and its bytes are the entry's. The version
/// probe executes the file, so an entry, containment and its bytes come first.
fn local_scanner(dir: &Path, manifest: &Value, target: &str) -> Result<PathBuf> {
    let relative = format!("{target}/{}", Kind::Usage.binary(target));
    let entry = &manifest["targets"][target];
    if entry["file"].as_str() != Some(relative.as_str()) {
        return Err(format!("The staged manifest has no {target} usage-log scanner entry.").into());
    }
    let folder = fs::canonicalize(dir)?;
    let resolved = fs::canonicalize(folder.join(&relative))
        .map_err(|e| format!("Missing the staged {target} usage-log scanner: {e}"))?;
    if !resolved.starts_with(&folder) {
        return Err(format!(
            "Refusing to run {}: it resolves outside the staged usage-log scanner folder.",
            resolved.display()
        )
        .into());
    }
    if !resolved.is_file()
        || sha(&fs::read(&resolved)?) != entry["sha256"]
        || json!(fs::metadata(&resolved)?.len()) != entry["size"]
    {
        return Err(format!("The {target} usage-log scanner does not match its manifest.").into());
    }
    Ok(resolved)
}
/// Refuse a folder or manifest whose real path leaves `containment`, and answer the real path so the
/// caller reads exactly the file it proved.
fn contained_in(containment: &Path, from: &Path, what: &str) -> Result<PathBuf> {
    let resolved = fs::canonicalize(from).map_err(|e| format!("Missing the {what}: {e}"))?;
    if resolved.starts_with(containment) {
        return Ok(resolved);
    }
    Err(format!(
        "Refusing to read the {what} {}: it resolves outside the package root {}.",
        resolved.display(),
        containment.display()
    )
    .into())
}

/// Require a current, runnable local scanner in a package staged from this checkout.
pub fn verify_local_dist(root: &Path, dir: &Path) -> Result<Value> {
    verify_local_dist_within(root, dir, root)
}

/// Require a current, runnable local scanner whose folder and manifest resolve inside
/// `containment`: the source checkout while staging, the package's own root for an installed copy.
/// Containment and the manifest entry come before the version probe executes the file.
pub fn verify_local_dist_within(root: &Path, dir: &Path, containment: &Path) -> Result<Value> {
    let containment = fs::canonicalize(containment)?;
    let folder = contained_in(&containment, dir, "usage-log scanner folder")?;
    let manifest_path = contained_in(
        &containment,
        &folder.join("manifest.json"),
        "usage-log scanner manifest",
    )?;
    let result = verify_dist(root, Kind::Usage, &folder)?;
    let target = local_target()?;
    let manifest = read_json(&manifest_path)?;
    let answer = version_of(&local_scanner(&folder, &manifest, target)?)?;
    if manifest["name"] != "aac-usage-scan"
        || manifest["protocol"] != protocol(root)?
        || manifest["version"] != version(root, Kind::Usage)?
        || manifest["sourceSha256"] != source_hash(root, Kind::Usage)?
        || answer["name"] != manifest["name"]
        || answer["target"] != target
        || answer["protocol"] != manifest["protocol"]
        || answer["version"] != manifest["version"]
    {
        return Err("Local scanner does not match current source or protocol".into());
    }
    Ok(result)
}
/// Copy the dashboard binary and compatibility command names.
pub fn stage_dashboard(destination: &Path, artifacts: &Path) -> Result<()> {
    fs::create_dir_all(destination)?;
    for name in [
        "aac-http",
        "ai-account-center",
        "ccs",
        "ccs-droid",
        "ccsd",
        "ccs-codex",
        "ccsx",
        "ccsxp",
    ] {
        let ext = if cfg!(windows) { ".exe" } else { "" };
        let original = if name == "aac-http" {
            "aac-http"
        } else {
            "ccs"
        };
        let out = destination.join(format!("{name}{ext}"));
        fs::copy(artifacts.join(format!("{original}{ext}")), &out)?;
        mode(&out, 0o755)?;
    }
    Ok(())
}
/// Update npm command paths only inside a package staging directory.
pub fn stage_manifest(root: &Path) -> Result<()> {
    if root.join(".git").exists() || root.join("src").exists() {
        return Err("Platform metadata must be written in a package staging directory.".into());
    }
    let path = root.join("package.json");
    let mut m = read_json(&path)?;
    for name in [
        "ai-account-center",
        "ccs",
        "ccs-droid",
        "ccsd",
        "ccs-codex",
        "ccsx",
        "ccsxp",
    ] {
        let rel = format!(
            "dist/native/{name}{}",
            if cfg!(windows) { ".exe" } else { "" }
        );
        if !root.join(&rel).is_file() {
            return Err(format!("Missing {rel}").into());
        }
        m["bin"][name] = json!(rel)
    }
    write_json(&path, &m)
}
fn target_dir(cwd: &Path) -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .map(|p| if p.is_absolute() { p } else { cwd.join(p) })
        .unwrap_or_else(|| cwd.join("target"))
}
fn catalog_entry(root: &Path) -> Result<()> {
    let target = local_target()?;
    let k = Kind::Agent;
    let file = root
        .join(k.crate_dir())
        .join("prebuilt")
        .join(target)
        .join(format!("{}.json", k.binary(target)));
    let note = read_json(&file)?;
    println!(
        "[i] Trusted-catalog entry (review, then commit into agent-artifacts.json):\n{}",
        serde_json::to_string_pretty(
            &json!({"target":target,"version":note["version"],"sha256":note["sha256"],"file":format!("dist/agent/{target}/{}",k.binary(target))})
        )?
    );
    Ok(())
}
fn build_native(root: &Path, kind: Kind) -> Result<()> {
    let cwd = if kind == Kind::Agent {
        root.to_path_buf()
    } else {
        root.join(kind.crate_dir())
    };
    let target = local_target()?;
    let output = target_dir(&cwd);
    let nas_agent = kind == Kind::Agent && crate::system_hostname() == "ubuntu-agent-nas1";
    if nas_agent {
        loop {
            let text = fs::read_to_string("/proc/meminfo")?;
            let kb = text
                .lines()
                .find_map(|l| l.strip_prefix("MemAvailable:"))
                .and_then(|l| l.split_whitespace().next())
                .and_then(|n| n.parse::<u64>().ok())
                .unwrap_or(u64::MAX);
            if kb >= 6 * 1024 * 1024 {
                break;
            }
            println!(
                "[i] Nas1: waiting for 6 GB available memory before cargo (re-check in 30 s)..."
            );
            std::thread::sleep(std::time::Duration::from_secs(30));
        }
    }
    let mut command = Command::new(if nas_agent { "nice" } else { "cargo" });
    if nas_agent {
        command.args(["-n", "19", "cargo"]);
    }
    command.args(["build", "--release", "--locked"]);
    if kind == Kind::Agent {
        command.args(["-p", "aac-agent"]);
    }
    command
        .args([
            "-j",
            &std::env::var("CARGO_BUILD_JOBS").unwrap_or("2".into()),
        ])
        .current_dir(&cwd)
        .env("CARGO_TARGET_DIR", &output);
    execute(&mut command)?;
    let binary = kind.binary(target);
    let dest = root
        .join(kind.crate_dir())
        .join("prebuilt")
        .join(target)
        .join(&binary);
    fs::create_dir_all(dest.parent().ok_or("Missing artifact parent")?)?;
    fs::copy(output.join("release").join(&binary), &dest)?;
    mode(&dest, 0o755)?;
    let answer = version_of(&dest)?;
    if answer["target"] != target
        || (kind == Kind::Agent && answer["name"] != kind.name())
        || (kind == Kind::Usage
            && (answer["name"] != kind.name()
                || answer["protocol"] != protocol(root)?
                || answer["version"] != version(root, kind)?))
    {
        return Err("Built binary failed version identity check".into());
    }
    let rustc = Command::new("rustc")
        .arg("--version")
        .current_dir(cwd)
        .output()?;
    write_json(
        &dest.with_file_name(format!("{binary}.json")),
        &json!({"target":target,"sha256":sha(&fs::read(&dest)?),"size":fs::metadata(&dest)?.len(),"sourceSha256":source_hash(root,kind)?,"version":answer["version"],"protocol":answer["protocol"],"rustc":String::from_utf8_lossy(&rustc.stdout).trim(),"builtAt":chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis,true)}),
    )?;
    if kind == Kind::Agent {
        copy_only(root, kind)?;
        catalog_entry(root)?
    }
    Ok(())
}
/// `build {ui|dashboard|agent|usage-scan|cursor-account}` dispatch.
pub fn run(root: &Path, args: &[String]) -> Result<()> {
    let sub = args.first().map(String::as_str).unwrap_or("ui");
    let copy = args.iter().any(|a| a == "--copy-only");
    match sub {
        "ui" => crate::ui::build_ui(root).map(|_| ()),
        "dashboard" | "dashboard-native" => {
            if let Some(i) = args.iter().position(|a| a == "--manifest") {
                return stage_manifest(Path::new(args.get(i + 1).ok_or("Missing staging root")?));
            }
            let output = target_dir(root);
            let no = std::env::var("AAC_NO_LOCAL_RUST_BUILD").as_deref() == Ok("1");
            if !copy && !no {
                execute(
                    Command::new("cargo")
                        .args([
                            "build",
                            "--release",
                            "--locked",
                            "-j",
                            &std::env::var("CARGO_BUILD_JOBS").unwrap_or("2".into()),
                            "-p",
                            "aac-http",
                            "--bin",
                            "aac-http",
                            "--bin",
                            "ccs",
                        ])
                        .current_dir(root)
                        .env("CARGO_TARGET_DIR", &output)
                        .env("CARGO_PROFILE_RELEASE_LTO", "thin")
                        .env("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "16"),
                )?
            }
            if no
                && !output
                    .join("release")
                    .join(if cfg!(windows) {
                        "aac-http.exe"
                    } else {
                        "aac-http"
                    })
                    .exists()
            {
                eprintln!(
                    "[!] AAC_NO_LOCAL_RUST_BUILD=1 and no prebuilt dashboard binaries: skipping the native dashboard stage."
                );
                Ok(())
            } else {
                stage_dashboard(&root.join("dist/native"), &output.join("release"))
            }
        }
        "agent" | "usage-scan" | "cursor-account" => {
            let kind = match sub {
                "agent" => Kind::Agent,
                "usage-scan" => Kind::Usage,
                _ => Kind::Cursor,
            };
            if copy {
                copy_only(root, kind)?;
            } else if kind == Kind::Agent && args.iter().any(|a| a == "--catalog-entry") {
                catalog_entry(root)?
            } else {
                build_native(root, kind)?;
                if args.iter().any(|a| a == "--stage") {
                    copy_only(root, kind)?;
                    if kind == Kind::Usage {
                        verify_local_dist(root, &root.join(kind.dist()))?;
                    }
                }
            }
            Ok(())
        }
        _ => Err(format!("Unknown build command: {sub}").into()),
    }
}

#[cfg(test)]
mod tests {
    /// Every case here is a POSIX shell fixture, so the module's imports are POSIX too.
    #[cfg(unix)]
    use super::*;

    /// A kept temporary directory with this prefix.
    #[cfg(unix)]
    fn scratch(prefix: &str) -> PathBuf {
        tempfile::Builder::new()
            .prefix(prefix)
            .tempdir()
            .expect("fixture")
            .keep()
    }

    /// A usage-log manifest whose one target entry names this target's own scanner and its bytes.
    #[cfg(unix)]
    fn manifest_with(bytes: &[u8]) -> Value {
        let target = local_target().expect("target");
        let mut targets = serde_json::Map::new();
        targets.insert(
            target.to_string(),
            json!({
                "file": format!("{target}/{}", Kind::Usage.binary(target)),
                "sha256": sha(bytes),
                "size": bytes.len(),
            }),
        );
        json!({"name":"aac-usage-scan","targets":targets})
    }

    /// A shell script that records that it ran, plus the record's path.
    #[cfg(unix)]
    fn runnable_scanner(script: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let executed = script.with_extension("executed");
        fs::write(
            script,
            format!(
                "#!/bin/sh\ntouch '{}'\necho '{{\"name\":\"aac-usage-scan\",\"target\":\"{}\",\"version\":\"1\"}}'\n",
                executed.display(),
                local_target().expect("target")
            ),
        )
        .expect("fixture");
        fs::set_permissions(script, fs::Permissions::from_mode(0o755)).expect("fixture");
        executed
    }

    /// The staged usage-log folder's manifest, and the local scanner's own path inside it.
    #[cfg(unix)]
    fn staged(dir: &Path, manifest: &Value) -> (PathBuf, PathBuf) {
        let target = local_target().expect("target");
        let file = dir.join(target).join(Kind::Usage.binary(target));
        fs::create_dir_all(file.parent().expect("parent")).expect("fixture");
        fs::write(
            dir.join("manifest.json"),
            serde_json::to_string(manifest).expect("manifest"),
        )
        .expect("fixture");
        (dir.join("manifest.json"), file)
    }

    #[cfg(unix)]
    #[test]
    fn a_local_scanner_without_its_manifest_cannot_run() {
        let fixture = tempfile::tempdir().expect("source root");
        let root = fixture.path();
        let dir = root.join("dist/native/aac-usage");
        let target = local_target().expect("target");
        fs::create_dir_all(dir.join(target)).expect("scanner directory");
        let executed = runnable_scanner(&dir.join(target).join(Kind::Usage.binary(target)));
        assert!(verify_local_dist(root, &dir).is_err());
        assert!(!executed.exists());
    }

    /// Sol review, Medium 3: the version probe runs the scanner, so the manifest entry, containment
    /// and the entry's bytes are proved first.
    #[cfg(unix)]
    #[test]
    fn the_local_scanner_is_proved_before_its_version_probe_runs() {
        use std::os::unix::fs::symlink;
        let root = scratch("aac-x4-source-");
        let outside = scratch("aac-x4-outside-");
        let dir = root.join("dist/native/aac-usage");

        // No manifest entry for this target: nothing names the file, so nothing may run it.
        let (manifest, file) = staged(&dir, &json!({"name":"aac-usage-scan","targets":{}}));
        let executed = runnable_scanner(&file);
        let error = verify_local_dist(&root, &dir)
            .expect_err("a scanner no manifest entry names is refused")
            .to_string();
        assert!(
            !executed.exists(),
            "the scanner ran without a manifest entry"
        );
        assert!(error.contains("usage-log scanner entry"), "{error}");
        assert!(manifest.exists());

        // An entry whose file resolves outside the staged folder: the bytes match, containment refuses.
        let outside_script = outside.join("aac-usage-scan");
        let executed = runnable_scanner(&outside_script);
        let bytes = fs::read(&outside_script).expect("fixture");
        fs::remove_file(&file).expect("fixture");
        symlink(&outside_script, &file).expect("fixture");
        let target = local_target().expect("target");
        let entry = json!({
            "file": format!("{target}/{}", Kind::Usage.binary(target)),
            "sha256": sha(&bytes),
            "size": bytes.len(),
        });
        let mut targets = serde_json::Map::new();
        targets.insert(target.to_string(), entry);
        let (_, _) = staged(&dir, &json!({"name":"aac-usage-scan","targets":targets}));
        let error = verify_local_dist(&root, &dir)
            .expect_err("a scanner that resolves outside the staged folder is refused")
            .to_string();
        assert!(
            !executed.exists(),
            "the scanner ran before its containment was refused"
        );
        assert!(error.contains("resolves outside"), "{error}");
    }

    /// Round 7, item 2: a scanner folder that alone resolves outside the checkout is refused before
    /// its manifest is read, even though the folder's manifest and scanner do match.
    #[cfg(unix)]
    #[test]
    fn the_scanner_folder_outside_the_checkout_is_refused() {
        use std::os::unix::fs::symlink;
        let target = local_target().expect("target");
        let child = Path::new(target).join(Kind::Usage.binary(target));
        let root = scratch("aac-r7-source-");
        let outside = scratch("aac-r7-outside-");
        let file = outside.join(&child);
        fs::create_dir_all(file.parent().expect("parent")).expect("fixture");
        let executed = runnable_scanner(&file);
        let bytes = fs::read(&file).expect("fixture");
        fs::write(
            outside.join("manifest.json"),
            manifest_with(&bytes).to_string(),
        )
        .expect("fixture");
        let dir = root.join("dist/native/aac-usage");
        fs::create_dir_all(dir.parent().expect("parent")).expect("fixture");
        symlink(&outside, &dir).expect("fixture");
        let error = verify_local_dist(&root, &dir)
            .expect_err("a scanner folder outside the checkout is refused")
            .to_string();
        assert!(
            !executed.exists(),
            "the scanner ran from a folder outside the checkout"
        );
        assert!(
            error.contains("scanner folder") && error.contains("resolves outside"),
            "{error}"
        );
    }

    /// Round 7, item 2: a manifest that alone resolves outside the checkout is refused before it is
    /// read, even though the scanner beside it is inside and its bytes match.
    #[cfg(unix)]
    #[test]
    fn the_scanner_manifest_outside_the_checkout_is_refused() {
        use std::os::unix::fs::symlink;
        let target = local_target().expect("target");
        let child = Path::new(target).join(Kind::Usage.binary(target));
        let root = scratch("aac-r7-source-");
        let outside = scratch("aac-r7-outside-");
        let dir = root.join("dist/native/aac-usage");
        let file = dir.join(&child);
        fs::create_dir_all(file.parent().expect("parent")).expect("fixture");
        let executed = runnable_scanner(&file);
        let bytes = fs::read(&file).expect("fixture");
        let manifest = outside.join("manifest.json");
        fs::write(&manifest, manifest_with(&bytes).to_string()).expect("fixture");
        symlink(&manifest, dir.join("manifest.json")).expect("fixture");
        let error = verify_local_dist(&root, &dir)
            .expect_err("a manifest outside the checkout is refused")
            .to_string();
        assert!(
            !executed.exists(),
            "the scanner ran before its manifest's containment was refused"
        );
        assert!(
            error.contains("manifest") && error.contains("resolves outside"),
            "{error}"
        );
    }

    /// Round 7, item 2: the containment root is explicit, so an installed copy outside the checkout
    /// proves its scanner against its own package root and still reaches the version probe.
    #[cfg(unix)]
    #[test]
    fn the_installed_copy_is_proved_against_its_own_root() {
        let checkout = scratch("aac-r7-checkout-");
        let installed = scratch("aac-r7-installed-");
        let dir = installed.join("dist/native/aac-usage");
        let target = local_target().expect("target");
        let file = dir.join(target).join(Kind::Usage.binary(target));
        fs::create_dir_all(file.parent().expect("parent")).expect("fixture");
        let executed = runnable_scanner(&file);
        let bytes = fs::read(&file).expect("fixture");
        fs::write(dir.join("manifest.json"), manifest_with(&bytes).to_string()).expect("fixture");

        let error = verify_local_dist_within(&checkout, &dir, &installed)
            .expect_err("the fixture checkout carries no source tables to compare against")
            .to_string();
        assert!(
            executed.exists(),
            "an installed copy's own scanner stays runnable: {error}"
        );
        assert!(!error.contains("resolves outside"), "{error}");

        let error = verify_local_dist(&checkout, &dir)
            .expect_err("the same folder is outside the checkout")
            .to_string();
        assert!(
            error.contains("resolves outside the package root"),
            "{error}"
        );
    }
}
