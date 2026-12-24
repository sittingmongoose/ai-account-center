//! Deterministic Leptos packaging and source validation.
use crate::build::{Result, execute, mode, read_json, sha, write_json};
use crate::test_part::Part;
use aac_sw::policy::{is_scene_file, page_identity};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
/// Pinned Leptos version.
pub const LEPTOS_VERSION: &str = "0.9.0-rc1";
const SKIP: &[&str] = &[".gitignore", ".npmignore", "package.json", "README.md"];
const TEST_PROGRAMS: &[(&str, &str)] = &[
    ("ffmpeg", "ffmpeg"),
    ("glslangValidator", "glslang-tools"),
    ("spirv-cross", "spirv-cross"),
    ("spirv-dis", "spirv-tools"),
    ("spirv-opt", "spirv-tools"),
    ("spirv-val", "spirv-tools"),
];
/// Sorted POSIX paths, refusing symbolic links.
pub fn list_files(root: &Path) -> Result<Vec<String>> {
    list_files_except(root, None)
}
fn list_files_except(root: &Path, excluded: Option<&str>) -> Result<Vec<String>> {
    let mut out = Vec::new();
    collect(root, "", excluded, &mut out)?;
    Ok(out)
}
fn collect(root: &Path, rel: &str, excluded: Option<&str>, out: &mut Vec<String>) -> Result<()> {
    if excluded == Some(rel) {
        return Ok(());
    }
    let p = root.join(rel);
    let stat = match fs::symlink_metadata(&p) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    if stat.is_symlink() {
        return Err("Dashboard build inputs/output must not contain symlinks.".into());
    }
    if stat.is_dir() {
        let mut entries = fs::read_dir(p)?.collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name().to_string_lossy().into_owned();
            collect(
                root,
                &if rel.is_empty() {
                    name
                } else {
                    format!("{rel}/{name}")
                },
                excluded,
                out,
            )?
        }
    } else if stat.is_file() {
        out.push(rel.to_string())
    }
    Ok(())
}
fn hash_rows(rows: impl IntoIterator<Item = (String, Vec<u8>)>) -> Value {
    let mut rows: Vec<_> = rows.into_iter().collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    let count = rows.len();
    let mut h = Sha256::new();
    for (p, b) in rows {
        h.update(p);
        h.update([0]);
        h.update(b);
        h.update([0]);
    }
    json!({"sha256":crate::build::hex(&h.finalize()),"files":count})
}
/// Fingerprint raw bytes and normalized relative paths, without following links.
pub fn fingerprint_inputs(root: &Path, inputs: &[String]) -> Result<Value> {
    let stat = match fs::symlink_metadata(root) {
        Ok(stat) => stat,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err("The Leptos build root is missing; the checkout is incomplete.".into());
        }
        Err(e) => return Err(e.into()),
    };
    if stat.is_symlink() || !stat.is_dir() {
        return Err("Leptos build root must be a real folder.".into());
    }
    let mut files = Vec::new();
    for input in inputs {
        let normalized = input.replace('\\', "/");
        let parts: Vec<_> = normalized.split('/').collect();
        for n in 1..parts.len() {
            match fs::symlink_metadata(root.join(parts[..n].join("/"))) {
                Ok(s) if s.is_symlink() || !s.is_dir() => {
                    return Err("Leptos build inputs must not be symlinks.".into());
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                Err(e) => return Err(e.into()),
                _ => (),
            }
        }
        collect(root, &normalized, None, &mut files)?;
    }
    let mut rows = Vec::new();
    for p in files {
        rows.push((p.clone(), fs::read(root.join(p))?))
    }
    Ok(hash_rows(rows))
}
fn leptos_inputs() -> Vec<String> {
    include_str!("ui-inputs.txt")
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect()
}
/// Source stamp includes shared view and number types and the embedded page tables.
pub fn leptos_fingerprint(root: &Path) -> Result<Value> {
    fingerprint_inputs(&root.join("web-dashboard/leptos"), &[])?;
    fingerprint_inputs(root, &leptos_inputs())
}

pub(crate) const HOLOGRAM_MODULES: [(&str, usize); 5] = [
    ("hologram", 128 * 1024),
    ("detector", 2304 * 1024),
    ("landscapes", 384 * 1024),
    ("scenery", 5632 * 1024),
    ("acoustics", 832 * 1024),
];
const HOLOGRAM_SCRIPT: &str = "scripts/bundle-hologram.mjs";

pub(crate) fn hologram_path(name: &str, bytes: &[u8]) -> String {
    format!("pkg/{}/{name}.mjs", &sha(bytes)[..12])
}

pub(crate) fn sound_files() -> impl Iterator<Item = (String, usize)> {
    [
        "skyline", "columns", "ribbon", "heat", "stack", "deck", "ring", "beams",
    ]
    .into_iter()
    .flat_map(|kind| {
        [
            (format!("score-{kind}.mp3"), 4 * 1024 * 1024),
            (format!("field-{kind}.mp3"), 2 * 1024 * 1024),
        ]
    })
    .chain([("touch.mp3".to_owned(), 1024 * 1024)])
}

pub(crate) fn recording_path(name: &str, bytes: &[u8]) -> String {
    format!("pkg/{}/{name}", &sha(bytes)[..12])
}

pub(crate) const RECORDING_LIMIT: usize = 36 * 1024 * 1024;

pub(crate) fn check_recording_urls<'a>(
    source: &str,
    paths: impl Iterator<Item = &'a String>,
) -> Result<()> {
    let mut count = 0;
    for path in paths {
        if !['"', '\'', '`']
            .iter()
            .any(|quote| source.contains(&format!("{quote}/{path}{quote}")))
        {
            return Err(format!("The sound player does not reference /{path}.").into());
        }
        count += 1;
    }
    if count != sound_files().count() || source.matches(".mp3").count() != count {
        return Err("Incomplete landscape player recordings.".into());
    }
    Ok(())
}

fn package_recordings(root: &Path, files: &mut BTreeMap<String, Vec<u8>>) -> Result<String> {
    let dir = root.join("web-dashboard/hologram/recordings");
    let mut addresses = Vec::new();
    let mut total = 0;
    for (name, budget) in sound_files() {
        let bytes = fs::read(dir.join(&name))?;
        if bytes.len() > budget || bytes.len() < 1024 {
            return Err(format!("Unexpected landscape recording size for {name}").into());
        }
        total += bytes.len();
        if total > RECORDING_LIMIT {
            return Err("Landscape audio exceeds 36 MiB.".into());
        }
        let path = recording_path(&name, &bytes);
        addresses.push(format!("/{path}"));
        files.insert(path, bytes);
    }
    Ok(serde_json::to_string(&addresses)?)
}

fn bundle_hologram(root: &Path) -> Result<BTreeMap<String, String>> {
    let output = Command::new("bun")
        .arg(HOLOGRAM_SCRIPT)
        .current_dir(root)
        .output()?;
    if !output.status.success() {
        return Err(format!(
            "Hologram bundling failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    Ok(serde_json::from_slice(&output.stdout)?)
}

fn packaged_hologram(root: &Path, manifest: &Value) -> Result<BTreeMap<String, String>> {
    let mut modules = BTreeMap::new();
    let files = manifest["files"]
        .as_array()
        .ok_or("Missing packaged files")?;
    for (name, _) in HOLOGRAM_MODULES {
        let suffix = format!("/{name}.mjs");
        let path = files
            .iter()
            .filter_map(|row| row["path"].as_str())
            .find(|path| path.ends_with(&suffix))
            .ok_or("Missing packaged hologram module")?;
        if !crate::bundle::safe_path(path) {
            return Err("Invalid packaged hologram path".into());
        }
        let source = fs::read_to_string(root.join("dist/ui").join(path))?;
        if hologram_path(name, source.as_bytes()) != path {
            return Err("Incorrect packaged hologram module hash".into());
        }
        modules.insert(name.into(), source);
    }
    Ok(modules)
}

/// Render app files with runtime and stylesheet addresses.
pub fn staged_app_files(crate_dir: &Path, id: &str) -> Result<BTreeMap<String, Vec<u8>>> {
    render_app(crate_dir, id, bundle_hologram)
}

pub(crate) fn runtime_first(page: &str, id: &str) -> bool {
    page.split_once("/pkg/")
        .is_some_and(|(_, path)| path.starts_with(&format!("{id}/aac_web.js")))
}

fn render_app(
    crate_dir: &Path,
    id: &str,
    modules: impl FnOnce(&Path) -> Result<BTreeMap<String, String>>,
) -> Result<BTreeMap<String, Vec<u8>>> {
    let template = fs::read_to_string(crate_dir.join("index.html"))?;
    if !template.contains("{{PKG}}") || !template.contains("{{CSS}}") {
        return Err("The Leptos page template must reference {{PKG}} and {{CSS}}.".into());
    }
    let css = fs::read(crate_dir.join("style/app.css"))?;
    let mut html = template
        .replace("{{PKG}}", &format!("/pkg/{id}"))
        .replace("{{CSS}}", &format!("/app/app.css?v={}", &sha(&css)[..12]));
    let mut map = BTreeMap::new();
    let root = crate_dir
        .parent()
        .and_then(Path::parent)
        .ok_or("Missing dashboard root")?;
    if root.join(HOLOGRAM_SCRIPT).exists()
        || HOLOGRAM_MODULES
            .iter()
            .any(|(name, _)| html.contains(&format!("{{{{{}}}}}", name.to_uppercase())))
    {
        let mut bundles = modules(root)?;
        let player = bundles.get("acoustics").ok_or("Missing landscape player")?;
        if html.contains("{{RECORDINGS}}") || player.contains(".mp3") {
            if html.matches("{{RECORDINGS}}").count() != 1
                || !html.contains("aac-landscape-recordings")
            {
                return Err("Expected one landscape recording manifest.".into());
            }
            let list = package_recordings(root, &mut map)?;
            check_recording_urls(player, map.keys())?;
            html = html.replace("{{RECORDINGS}}", &list);
        }
        for (name, _) in HOLOGRAM_MODULES {
            let token = format!("{{{{{}}}}}", name.to_uppercase());
            if html.matches(&token).count() != 1 {
                return Err(format!("Expected one {token} loader in the dashboard.").into());
            }
            let bytes = bundles
                .remove(name)
                .filter(|s| !s.is_empty())
                .ok_or("Missing hologram bundle")?
                .into_bytes();
            let path = hologram_path(name, &bytes);
            html = html.replace(&token, &format!("/{path}"));
            map.insert(path, bytes);
        }
    }
    if html.contains("{{PAGE_ID}}") && !runtime_first(&html, id) {
        return Err("Older tabs need the runtime as the first package URL on the page.".into());
    }
    html = html.replace("{{PAGE_ID}}", &sha(html.as_bytes())[..12]);
    map.insert("app/index.html".into(), html.into_bytes());
    map.insert("app/app.css".into(), css);
    for font in ["MartianMono.ttf", "OFL-MartianMono.txt"] {
        map.insert(
            format!("app/{font}"),
            fs::read(crate_dir.join("fonts").join(font))?,
        );
    }
    Ok(map)
}
fn public_shell_files(public: &Path) -> Result<Vec<String>> {
    list_files_except(public, Some(SW_RUNTIME))
}

/// Hash the public sources (including the worker loader template) and the staged shell files.
pub fn shell_fingerprint(public: &Path, staged: &BTreeMap<String, Vec<u8>>) -> Result<Value> {
    let mut rows = Vec::new();
    for p in public_shell_files(public)? {
        rows.push((p.clone(), fs::read(public.join(p))?))
    }
    rows.extend(staged.iter().map(|(p, b)| (p.clone(), b.clone())));
    Ok(hash_rows(rows))
}
pub(crate) const FRAME_ROUTES: &[&str] = &[
    "/",
    "/app/home",
    "/app/analytics",
    "/app/accounts",
    "/app/status",
    "/app/scoreboard",
];

pub(crate) fn packaged_file(address: &str) -> Option<&str> {
    let path = address.split_once('?').map_or(address, |(path, _)| path);
    if FRAME_ROUTES.contains(&path) {
        Some("app/index.html")
    } else {
        path.strip_prefix('/')
    }
}

/// Canonical pages and sorted requestable assets for the service worker.
pub fn precache_list(files: &[String], css: &[u8]) -> Vec<String> {
    let mut out: Vec<_> = FRAME_ROUTES
        .iter()
        .map(|route| (*route).to_owned())
        .collect();
    let mut assets: Vec<_> = files
        .iter()
        .filter(|p| {
            p.as_str() != "app/index.html"
                && !matches!(p.as_str(), "sw.js" | SW_RUNTIME | "ui-build-manifest.json")
                && ![".d.ts", ".txt", ".md", ".br", ".gz"]
                    .iter()
                    .any(|ext| p.ends_with(ext))
                && !is_scene_file(&format!("/{p}"))
        })
        .cloned()
        .collect();
    assets.sort();
    out.extend(assets.iter().map(|p| {
        if p == "app/app.css" {
            format!("/app/app.css?v={}", &sha(css)[..12])
        } else {
            format!("/{p}")
        }
    }));
    out
}
/// Require unique placeholders before stamping. `copy` is what the worker installs: its precache list and the identity
/// of the one page behind the list's page addresses.
pub fn stamped_sw(source: &str, id: &str, copy: Option<(&[String], &str)>) -> Result<String> {
    let mut stamps = vec![("__AAC_BUILD_ID__", id.to_owned())];
    if let Some((precache, page)) = copy {
        stamps.push(("[/*__AAC_PRECACHE__*/]", serde_json::to_string(precache)?));
        stamps.push(("__AAC_PAGE_ID__", page.to_owned()));
    }
    let mut out = source.to_owned();
    for (token, stamp) in stamps {
        if out.matches(token).count() != 1 {
            return Err(format!("sw.js must name the {token} placeholder exactly once.").into());
        }
        out = out.replace(token, &stamp);
    }
    Ok(out)
}
/// Validate exact lock versions before invoking any compiler.
pub fn assert_pins(crate_dir: &Path) -> Result<()> {
    let lock: toml::Value = toml::from_str(&fs::read_to_string(crate_dir.join("Cargo.lock"))?)?;
    let packages = lock["package"].as_array().ok_or("Missing lock packages")?;
    for (name, version) in [
        ("leptos", LEPTOS_VERSION),
        ("wasm-bindgen", "0.2.130"),
        ("wasm-bindgen-futures", "0.4.80"),
        ("js-sys", "0.3.107"),
        ("web-sys", "0.3.107"),
    ] {
        let found: Vec<_> = packages
            .iter()
            .filter(|p| p["name"].as_str() == Some(name))
            .collect();
        if found.len() != 1 || found[0]["version"].as_str() != Some(version) {
            return Err(format!("Leptos Cargo.lock must resolve {name} to {version}.").into());
        }
    }
    Ok(())
}
fn leb(bytes: &[u8], at: &mut usize) -> Result<usize> {
    let mut value = 0usize;
    for shift in (0..usize::BITS).step_by(7) {
        let b = *bytes.get(*at).ok_or("truncated LEB128")?;
        *at += 1;
        value |= ((b & 127) as usize)
            .checked_shl(shift)
            .ok_or("oversize LEB128")?;
        if b < 128 {
            return Ok(value);
        }
    }
    Err("oversize LEB128".into())
}
/// The service worker crate, compiled by `build ui` beside the page (wasm-pack `--target no-modules`).
pub const SW_CRATE: &str = "crates/aac-sw";
/// The packaged worker runtime: wasm-bindgen's glue with the module inlined.
pub const SW_RUNTIME: &str = "sw-runtime.js";
pub(crate) const LEGACY_PUBLIC_SW_RUNTIME: &str = "web-dashboard/public/sw-runtime.js";
/// The function `sw-runtime.js` defines and sw.js calls for the module's bytes.
pub const SW_MODULE_FN: &str = "aacSwModule";

/// The `sw-runtime.js` bytes for one wasm-pack build of the worker: its glue, then the module as base64 and the
/// function that decodes it. A service worker decides synchronously, during its first fetch, which requests it
/// answers, so the module is compiled synchronously from these bytes (`initSync`) rather than fetched.
pub fn sw_runtime(glue: &str, wasm: &[u8]) -> String {
    use base64::Engine as _;
    let encoded = base64::engine::general_purpose::STANDARD.encode(wasm);
    format!(
        "// The dashboard's service worker runtime: GENERATED by `cargo run -p aac-xtask -- build ui` from crates/aac-sw\n\
         // (wasm-bindgen glue, then the WebAssembly module inlined). Do not edit; web-dashboard/public/sw.js loads it.\n\
         {glue}\n\
         function {SW_MODULE_FN}() {{\n  var text = atob('{encoded}');\n  var bytes = new Uint8Array(text.length);\n  \
         for (var i = 0; i < text.length; i++) bytes[i] = text.charCodeAt(i);\n  return bytes;\n}}\n",
        glue = glue.trim_end()
    )
}

fn read_sw_runtime(root: &Path) -> Result<Vec<u8>> {
    let pkg = root.join(SW_CRATE).join("pkg");
    let glue = fs::read_to_string(pkg.join("aac_sw.js"))?;
    let wasm = strip_names(&fs::read(pkg.join("aac_sw_bg.wasm"))?)?;
    Ok(sw_runtime(&glue, &wasm).into_bytes())
}

/// Remove only WebAssembly name custom sections.
pub fn strip_names(bytes: &[u8]) -> Result<Vec<u8>> {
    if bytes.get(..8) != Some(&[0, 97, 115, 109, 1, 0, 0, 0]) {
        return Err("The dashboard build output is not a valid WebAssembly module.".into());
    }
    let mut out = bytes[..8].to_vec();
    let mut at = 8;
    while at < bytes.len() {
        let start = at;
        let id = bytes[at];
        at += 1;
        let size = leb(bytes, &mut at)?;
        let end = at
            .checked_add(size)
            .filter(|e| *e <= bytes.len())
            .ok_or("truncated section")?;
        let mut keep = true;
        if id == 0 {
            let mut n = at;
            let len = leb(bytes, &mut n)?;
            let name_end = n
                .checked_add(len)
                .filter(|e| *e <= end)
                .ok_or("truncated custom section name")?;
            keep = &bytes[n..name_end] != b"name";
        }
        if keep {
            out.extend_from_slice(&bytes[start..end])
        }
        at = end;
    }
    Ok(out)
}
fn cache_root() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                .map(PathBuf::from)
                .unwrap_or_default()
                .join(".cache")
        })
        .join("ai-account-center")
}
/// Owner-file lock used alongside the legacy builder on platforms without flock.
/// The exact record is checked before release so an old owner cannot unlink a new one.
pub struct OwnerLock {
    file: PathBuf,
    record: Vec<u8>,
}
impl Drop for OwnerLock {
    fn drop(&mut self) {
        if fs::read(&self.file).ok().as_ref() == Some(&self.record) {
            let _ = fs::remove_file(&self.file);
        }
    }
}
fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn start_ticks(pid: u32) -> Option<String> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    Some(
        stat.get(stat.rfind(')')? + 2..)?
            .split_whitespace()
            .nth(19)?
            .to_string(),
    )
}
fn alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        matches!(
            nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid as i32), None),
            Ok(()) | Err(nix::errno::Errno::EPERM)
        )
    }
    #[cfg(not(unix))]
    {
        Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .output()
            .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("\"{pid}\"")))
    }
}
/// Classify legacy owner records using age, liveness and Linux process identity.
pub fn owner_is_stale(text: &[u8], now: u64) -> bool {
    let Ok(v) = serde_json::from_slice::<Value>(text) else {
        return true;
    };
    let Some(pid) = v["pid"]
        .as_u64()
        .filter(|p| *p > 0 && *p <= i32::MAX as u64)
    else {
        return true;
    };
    let Some(acquired) = v["acquiredAt"].as_u64() else {
        return true;
    };
    if now.saturating_sub(acquired) > 3 * 60 * 60 * 1000 || !alive(pid as u32) {
        return true;
    }
    if let Some(expected) = v["startTicks"].as_str()
        && let Some(current) = start_ticks(pid as u32)
    {
        return current != expected;
    }
    false
}
/// Acquire an exclusive-create owner file, reclaiming only stale records.
pub fn try_owner_file(file: &Path, now: u64) -> Result<Option<OwnerLock>> {
    fs::create_dir_all(file.parent().ok_or("Missing lock parent")?)?;
    let record = serde_json::to_vec(
        &json!({"pid":std::process::id(),"startTicks":start_ticks(std::process::id()),"acquiredAt":now,"host":crate::system_hostname().to_string_lossy()}),
    )?;
    for _ in 0..2 {
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(file)
        {
            Ok(mut f) => {
                f.write_all(&record)?;
                return Ok(Some(OwnerLock {
                    file: file.to_path_buf(),
                    record,
                }));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.into()),
        }
        let existing = match fs::read(file) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        if !owner_is_stale(&existing, now) {
            return Ok(None);
        }
        let aside = file.with_file_name(format!(
            "{}.stale-{}-{now}",
            file.file_name().unwrap_or_default().to_string_lossy(),
            std::process::id()
        ));
        if fs::rename(file, &aside).is_err() {
            continue;
        }
        if fs::read(&aside).ok().as_ref() != Some(&existing) {
            let _ = fs::hard_link(&aside, file);
        }
        fs::remove_file(aside)?;
    }
    Ok(None)
}
fn wait_for_build_lock<T>(
    wait: std::time::Duration,
    try_acquire: impl FnMut() -> Result<Option<T>>,
) -> Result<T> {
    let start = std::time::Instant::now();
    wait_for_build_lock_with(
        wait,
        try_acquire,
        || start.elapsed(),
        std::thread::sleep,
        |elapsed| {
            println!(
                "[i] Waiting for the UI build lane: another release wasm build is running ({:.0}s of {:.0}s).",
                elapsed.as_secs_f64(),
                wait.as_secs_f64()
            );
        },
    )
}

fn wait_for_build_lock_with<T>(
    wait: std::time::Duration,
    mut try_acquire: impl FnMut() -> Result<Option<T>>,
    elapsed: impl Fn() -> std::time::Duration,
    mut sleep: impl FnMut(std::time::Duration),
    mut notice: impl FnMut(std::time::Duration),
) -> Result<T> {
    use std::time::Duration;
    let mut next_notice = Duration::from_secs(60);
    loop {
        if let Some(guard) = try_acquire()? {
            return Ok(guard);
        }
        let elapsed = elapsed();
        if elapsed >= wait {
            return Err(
                "UI build lane busy (another release wasm build is running); retry later".into(),
            );
        }
        if elapsed >= next_notice {
            notice(elapsed);
            next_notice += Duration::from_secs(60);
        }
        sleep(Duration::from_secs(3).min(wait.saturating_sub(elapsed)));
    }
}

/// Shared kernel lock, released on process death, with an owner-file fallback.
pub fn with_build_lock<T>(
    file: &Path,
    wait: std::time::Duration,
    run: impl FnOnce() -> Result<T>,
) -> Result<T> {
    use fs2::FileExt;
    let use_flock = cfg!(target_os = "linux")
        && Command::new("flock")
            .arg("--version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
    if !use_flock {
        let _guard = wait_for_build_lock(wait, || try_owner_file(file, now_millis()))?;
        return run();
    }
    fs::create_dir_all(file.parent().ok_or("Missing lock parent")?)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(file)?;
    wait_for_build_lock(wait, || match lock.try_lock_exclusive() {
        Ok(()) => Ok(Some(())),
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
        Err(e) => Err(e.into()),
    })?;
    let result = run();
    lock.unlock()?;
    result
}

fn capture(command: &mut Command) -> Result<String> {
    let out = command.output()?;
    if !out.status.success() {
        return Err(format!("Command failed with {}", out.status).into());
    }
    Ok(String::from_utf8(out.stdout)?)
}
fn copy_package_tree(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        if SKIP.contains(&name.to_string_lossy().as_ref()) {
            continue;
        }
        let metadata = fs::symlink_metadata(entry.path())?;
        if metadata.is_symlink() {
            return Err("Dashboard build output must not contain symlinks.".into());
        }
        let dest = dst.join(name);
        if metadata.is_dir() {
            copy_package_tree(&entry.path(), &dest)?
        } else {
            fs::copy(entry.path(), dest)?;
        }
    }
    Ok(())
}
fn normalize_modes(dir: &Path) -> Result<()> {
    mode(dir, 0o755)?;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let meta = fs::symlink_metadata(entry.path())?;
        if meta.is_symlink() {
            return Err("Dashboard build output must not contain symlinks.".into());
        }
        if meta.is_dir() {
            normalize_modes(&entry.path())?
        } else {
            mode(&entry.path(), 0o644)?
        }
    }
    Ok(())
}
fn tool(name: &str) -> Command {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_default();
    let bin = home.join(".cargo/bin");
    let candidate = bin.join(format!("{name}{}", if cfg!(windows) { ".exe" } else { "" }));
    let mut command = Command::new(if candidate.exists() {
        candidate
    } else {
        PathBuf::from(name)
    });
    let mut paths = vec![bin];
    paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    if let Ok(path) = std::env::join_paths(paths) {
        command.env("PATH", path);
    }
    command
}
/// Precompress text and wasm assets with deterministic gzip and Brotli streams.
pub fn precompress_ui(dir: &Path) -> Result<Vec<Value>> {
    let mut entries = Vec::new();
    for p in list_files(dir)? {
        if p == "ui-build-manifest.json" {
            continue;
        }
        let ext = Path::new(&p)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase();
        if !["wasm", "js", "mjs", "css", "html", "svg", "json", "txt"].contains(&ext.as_str()) {
            continue;
        }
        let bytes = fs::read(dir.join(&p))?;
        if bytes.len() < 1024 {
            continue;
        }
        let encoder = brotlic::BrotliEncoderOptions::new()
            .quality(brotlic::Quality::best())
            .size_hint(bytes.len().try_into()?)
            .mode(if ext == "wasm" {
                brotlic::CompressionMode::Generic
            } else {
                brotlic::CompressionMode::Text
            })
            .build()?;
        let mut writer = brotlic::CompressorWriter::with_encoder(encoder, Vec::new());
        writer.write_all(&bytes)?;
        let br = writer.into_inner()?;
        let mut gz = flate2::GzBuilder::new()
            .mtime(0)
            .operating_system(3)
            .write(Vec::new(), flate2::Compression::new(9));
        gz.write_all(&bytes)?;
        for (encoding, suffix, compressed) in [("br", ".br", br), ("gzip", ".gz", gz.finish()?)] {
            if compressed.len() as f64 >= bytes.len() as f64 * 0.9 {
                continue;
            }
            let file = format!("{p}{suffix}");
            fs::write(dir.join(&file), &compressed)?;
            entries.push(json!({"path":p,"encoding":encoding,"file":file,"bytes":compressed.len(),"sha256":sha(&compressed)}));
        }
    }
    Ok(entries)
}
/// Every packaged original's bytes and hash: a file under the precompression floor has no
/// precompressed entry, so the manifest names it here and the verifier compares it.
pub fn packaged_files(dir: &Path) -> Result<Vec<Value>> {
    let mut entries = Vec::new();
    for p in list_files(dir)? {
        if p == "ui-build-manifest.json" || p.ends_with(".br") || p.ends_with(".gz") {
            continue;
        }
        let bytes = fs::read(dir.join(&p))?;
        entries.push(json!({"path":p,"bytes":bytes.len(),"sha256":sha(&bytes)}));
    }
    Ok(entries)
}
/// Commit only when this directory itself is the repository root.
pub fn read_build_commit(root: &Path) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--show-toplevel", "--short=8", "HEAD"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    let mut lines = text.lines();
    if fs::canonicalize(lines.next()?).ok()? != fs::canonicalize(root).ok()? {
        return None;
    }
    let commit = lines.next()?.trim();
    if (7..=40).contains(&commit.len())
        && commit
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        Some(commit.to_string())
    } else {
        None
    }
}
/// Package an already built wasm runtime. All inputs are validated before replacing the output.
pub fn package_ui(root: &Path) -> Result<Value> {
    let crate_dir = root.join("web-dashboard/leptos");
    let pkg = crate_dir.join("pkg");
    let public = root.join("web-dashboard/public");
    let source = leptos_fingerprint(root)?;
    let wasm = strip_names(&fs::read(pkg.join("aac_web_bg.wasm"))?)?;
    fs::metadata(pkg.join("aac_web.js"))?;
    let wasm_hash = sha(&wasm);
    let id = &wasm_hash[..12];
    let mut staged = staged_app_files(&crate_dir, id)?;
    staged.insert(SW_RUNTIME.into(), read_sw_runtime(root)?);
    let shell = shell_fingerprint(&public, &staged)?;
    let shell_hash = shell["sha256"].as_str().ok_or("Missing shell hash")?;
    let public_files = public_shell_files(&public)?;
    let mut files = public_files.clone();
    files.extend(staged.keys().cloned());
    files.extend(
        list_files(&pkg)?
            .into_iter()
            .filter(|p| {
                !SKIP.contains(
                    &Path::new(p)
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .as_ref(),
                )
            })
            .map(|p| format!("pkg/{id}/{p}")),
    );
    files.sort();
    files.dedup();
    let precache = precache_list(
        &files,
        staged.get("app/app.css").ok_or("Missing stylesheet")?,
    );
    let sw = if public.join("sw.js").exists() {
        let page = staged
            .get("app/index.html")
            .ok_or("Missing dashboard page")?;
        let page = page_identity(std::str::from_utf8(page)?)
            .ok_or("The dashboard page must carry its identity in data-aac-page.")?;
        Some(stamped_sw(
            &fs::read_to_string(public.join("sw.js"))?,
            &shell_hash[..12],
            Some((&precache, page)),
        )?)
    } else {
        None
    };
    match fs::remove_file(root.join(LEGACY_PUBLIC_SW_RUNTIME)) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => eprintln!("[!] Could not remove {LEGACY_PUBLIC_SW_RUNTIME}: {err}"),
    }
    let out = root.join("dist/ui");
    if out.exists() {
        fs::remove_dir_all(&out)?
    }
    for p in public_files {
        let dest = out.join(&p);
        fs::create_dir_all(dest.parent().ok_or("Missing public asset parent")?)?;
        fs::copy(public.join(p), dest)?;
    }
    copy_package_tree(&pkg, &out.join("pkg").join(id))?;
    fs::write(pkg.join("aac_web_bg.wasm"), &wasm)?;
    fs::write(out.join("pkg").join(id).join("aac_web_bg.wasm"), &wasm)?;
    if let Some(sw) = sw {
        fs::write(out.join("sw.js"), sw)?
    }
    for (p, b) in staged {
        let dest = out.join(p);
        fs::create_dir_all(dest.parent().ok_or("Missing staged asset parent")?)?;
        fs::write(dest, b)?;
    }
    let compressed = precompress_ui(&out)?;
    let packaged = packaged_files(&out)?;
    let mut manifest = json!({"schemaVersion":3,"framework":"leptos","version":LEPTOS_VERSION,"target":"wasm32-unknown-unknown","entry":"app/index.html","source":source,"buildId":id,"shellBuildId":&shell_hash[..12],"shell":shell});
    if let Some(commit) = read_build_commit(root) {
        manifest["commit"] = json!(commit)
    }
    manifest["wasm"] =
        json!({"path":format!("pkg/{id}/aac_web_bg.wasm"),"bytes":wasm.len(),"sha256":wasm_hash});
    manifest["files"] = json!(packaged);
    manifest["precompressed"] = json!(compressed);
    write_json(&out.join("ui-build-manifest.json"), &manifest)?;
    normalize_modes(&out)?;
    Ok(manifest)
}
fn lock_wait(raw: Option<&str>) -> std::time::Duration {
    use std::time::Duration;
    raw.filter(|raw| !raw.is_empty())
        .and_then(|raw| raw.trim().parse::<f64>().ok())
        .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
        .unwrap_or(Duration::from_secs(600))
}

fn require_rust_version(rust: &str) -> Result<()> {
    let format = regex::Regex::new(r"^rustc ([0-9]+)\.([0-9]+)\.([0-9]+)")?;
    let version = format.captures(rust).and_then(|captures| {
        Some((
            captures[1].parse::<u64>().ok()?,
            captures[2].parse::<u64>().ok()?,
            captures[3].parse::<u64>().ok()?,
        ))
    });
    if version.is_none_or(|version| version < (1, 99, 1)) {
        return Err("The dashboard requires Rust 1.99.1 or newer. Install the pinned browser toolchain with rustup toolchain install 1.99.1.".into());
    }
    Ok(())
}

fn require_browser_toolchain(
    crate_dir: &Path,
    mut capture: impl FnMut(&mut Command) -> Result<String>,
) -> Result<()> {
    let rust = capture(tool("rustc").arg("--version").current_dir(crate_dir))?;
    require_rust_version(&rust)?;
    if !capture(
        tool("rustup")
            .args(["target", "list", "--installed"])
            .current_dir(crate_dir),
    )?
    .split_whitespace()
    .any(|s| s == "wasm32-unknown-unknown")
    {
        return Err(
            "Install the browser target with rustup target add wasm32-unknown-unknown.".into(),
        );
    }
    if capture(tool("wasm-pack").arg("--version").current_dir(crate_dir))?.trim()
        != "wasm-pack 0.15.1"
    {
        return Err("The dashboard requires wasm-pack 0.15.1. Run cargo install wasm-pack --version 0.15.1 --locked.".into());
    }
    Ok(())
}

/// Validate toolchain and pins, serialize compilation, then package its output.
pub fn build_ui(root: &Path) -> Result<Value> {
    if std::env::var("AAC_NO_LOCAL_RUST_BUILD").as_deref() == Ok("1") {
        return Err("This machine sets AAC_NO_LOCAL_RUST_BUILD=1, so the dashboard is not compiled here. Build on a build host (the landing gate or the Windows build recipe) instead.".into());
    }
    let crate_dir = root.join("web-dashboard/leptos");
    leptos_fingerprint(root)?;
    if !crate_dir.join("Cargo.toml").is_file() {
        return Err("Missing the Leptos dashboard crate: web-dashboard/leptos/Cargo.toml.".into());
    }
    assert_pins(&crate_dir)?;
    require_browser_toolchain(&crate_dir, capture)?;
    let cache = cache_root();
    let checkout = fs::canonicalize(root)?;
    let target = match std::env::var_os("CARGO_TARGET_DIR").filter(|path| !path.is_empty()) {
        Some(path) => {
            let id = aac_core::sha256_hex(checkout.as_os_str().as_encoded_bytes());
            checkout.join(path).join(format!("aac-ui-{}", &id[..16]))
        }
        None => checkout.join("target/aac-ui"),
    };
    let wait = lock_wait(std::env::var("AAC_UI_BUILD_LOCK_WAIT_S").ok().as_deref());
    with_build_lock(&cache.join("ui-build.lock"), wait, || {
        execute(
            tool("wasm-pack")
                .arg("build")
                .arg(&crate_dir)
                .args([
                    "--release",
                    "--target",
                    "web",
                    "--out-dir",
                    "pkg",
                    "--out-name",
                    "aac_web",
                    "--",
                    "--locked",
                ])
                .current_dir(root)
                .env("CARGO_TARGET_DIR", &target),
        )?;
        execute(
            tool("wasm-pack")
                .arg("build")
                .arg(root.join(SW_CRATE))
                .args([
                    "--release",
                    "--target",
                    "no-modules",
                    "--out-dir",
                    "pkg",
                    "--out-name",
                    "aac_sw",
                    "--no-typescript",
                    "--",
                    "--locked",
                ])
                .current_dir(root)
                .env("CARGO_TARGET_DIR", &target)
                .env("CARGO_PROFILE_RELEASE_OPT_LEVEL", "z")
                .env("CARGO_PROFILE_RELEASE_STRIP", "false"),
        )
    })?;
    let m = package_ui(root)?;
    println!(
        "[OK] Leptos {LEPTOS_VERSION} dashboard: {} bytes of WebAssembly.",
        m["wasm"]["bytes"]
    );
    Ok(m)
}
/// Validate source and shell stamps after the release lane's complete bundle verification.
pub fn validate_stamps(root: &Path) -> Result<Value> {
    let dir = root.join("dist/ui");
    let manifest_path = dir.join("ui-build-manifest.json");
    if !manifest_path.is_file() {
        return Err("The dashboard is not built. Run cargo run -p aac-xtask -- build ui.".into());
    }
    let manifest = read_json(&manifest_path)?;
    validate_manifest_stamps(root, &manifest, || Ok(fs::read(dir.join(SW_RUNTIME))?))
}

pub(crate) fn validate_manifest_stamps(
    root: &Path,
    manifest: &Value,
    read_worker: impl FnOnce() -> Result<Vec<u8>>,
) -> Result<Value> {
    let source = leptos_fingerprint(root)?;
    if manifest["source"] != source {
        return Err(
            "Dashboard source changed after the build. Run cargo run -p aac-xtask -- build ui."
                .into(),
        );
    }
    let id = manifest["buildId"].as_str().ok_or("Missing build id")?;
    let mut staged = render_app(&root.join("web-dashboard/leptos"), id, |root| {
        packaged_hologram(root, manifest)
    })?;
    staged.insert(SW_RUNTIME.into(), read_worker()?);
    let shell = shell_fingerprint(&root.join("web-dashboard/public"), &staged)?;
    let hash = shell["sha256"].as_str().ok_or("Missing shell hash")?;
    if manifest["shell"] != shell || manifest["shellBuildId"] != hash[..12] {
        return Err(
            "Dashboard shell changed after the build. Run cargo run -p aac-xtask -- build ui."
                .into(),
        );
    }
    Ok(source)
}
fn dashboard_tests(root: &Path, part: Part) -> Result<Vec<String>> {
    let mut tests = list_files(&root.join("web-dashboard/tests"))?
        .into_iter()
        .filter(|s| !s.contains('/') && s.ends_with(".test.mjs"))
        .map(|s| format!("web-dashboard/tests/{s}"))
        .filter(|s| part.holds(s))
        .collect::<Vec<_>>();
    tests.sort();
    Ok(tests)
}
fn is_installed(program: &str) -> bool {
    let started = Command::new(program)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    !matches!(started, Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}
fn require_test_programs(installed: impl Fn(&str) -> bool) -> Result<()> {
    let missing = TEST_PROGRAMS
        .iter()
        .filter(|(program, _)| !installed(program))
        .map(|(program, package)| format!("{program} (Ubuntu package {package})"))
        .collect::<Vec<_>>();
    if missing.is_empty() {
        return Ok(());
    }
    Err(format!(
        "The dashboard tests call programs this machine does not have: {}",
        missing.join(", ")
    )
    .into())
}
/// UI validation entry point using the release package verifier.
pub fn run(root: &Path, args: &[String]) -> Result<()> {
    let part = match args {
        [] => Part::WHOLE,
        [flag, part] if flag == "--part" => Part::parse(part)?,
        _ => return Err("Usage: aac-xtask ui-validate [--part <part>/<parts>]".into()),
    };
    validate_with(root, part, |dir| crate::bundle::verify(dir).map(|_| ()))
}
/// Validate source stamps together with the complete release verifier.
fn validate_with(
    root: &Path,
    part: Part,
    verify_bundle: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    let crate_dir = root.join("web-dashboard/leptos");
    assert_pins(&crate_dir)?;
    execute(
        tool("cargo")
            .args(["fmt", "--manifest-path"])
            .arg(crate_dir.join("Cargo.toml"))
            .arg("--check")
            .current_dir(&crate_dir),
    )?;
    require_test_programs(is_installed)?;
    execute(
        Command::new("node")
            .arg("--test")
            .args(dashboard_tests(root, part)?)
            .current_dir(root),
    )?;
    verify_bundle(&root.join("dist/ui"))?;
    let source = validate_stamps(root)?;
    println!(
        "[OK] Leptos {LEPTOS_VERSION} UI validated against {} current build inputs.",
        source["files"]
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_test_program_is_named_with_its_package() {
        assert!(require_test_programs(|_| true).is_ok());
        let refused =
            require_test_programs(|program| program != "spirv-cross" && program != "ffmpeg")
                .expect_err("two programs are missing")
                .to_string();
        assert_eq!(
            refused,
            "The dashboard tests call programs this machine does not have: \
             ffmpeg (Ubuntu package ffmpeg), spirv-cross (Ubuntu package spirv-cross)"
        );
    }

    #[test]
    fn a_program_that_cannot_be_found_is_not_installed() {
        assert!(is_installed("cargo"));
        assert!(!is_installed("aac-no-such-shader-compiler"));
    }

    #[test]
    fn soundtrack_package_names_seventeen_recordings_and_installs_none() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let dest = root.join("web-dashboard/hologram/recordings");
        fs::create_dir_all(&dest)?;
        let mut bytes = vec![0; 2048];
        for (n, (name, _)) in sound_files().enumerate() {
            bytes[0] = u8::try_from(n)?;
            fs::write(dest.join(name), &bytes)?;
        }
        let pack = || -> Result<Vec<String>> {
            let mut files = BTreeMap::new();
            let list: Vec<String> = serde_json::from_str(&package_recordings(root, &mut files)?)?;
            let cache = precache_list(&files.keys().cloned().collect::<Vec<_>>(), b"");
            assert_eq!(files.len(), 17);
            assert_eq!(list.len(), files.len());
            assert_eq!(cache, FRAME_ROUTES);
            Ok(list)
        };
        let a = pack()?;
        bytes[0] = 45;
        let path = dest.join("score-skyline.mp3");
        fs::write(&path, &bytes)?;
        let b = pack()?;
        assert_ne!(a[0], b[0]);
        assert_eq!(a[1..], b[1..]);
        assert_eq!(
            b[0],
            format!("/pkg/{}/score-skyline.mp3", &sha(&bytes)[..12])
        );
        fs::write(&path, [0; 64])?;
        assert!(package_recordings(root, &mut BTreeMap::new()).is_err());
        fs::remove_file(&path)?;
        assert!(package_recordings(root, &mut BTreeMap::new()).is_err());
        Ok(())
    }

    #[test]
    fn the_test_list_is_named_from_the_checkout_so_a_long_folder_name_cannot_overflow_it()
    -> Result<()> {
        let dir = tempfile::tempdir()?;
        let tests = dir.path().join("web-dashboard/tests");
        fs::create_dir_all(tests.join("browser"))?;
        for name in [
            "worlds.test.mjs",
            "alpine.test.mjs",
            "helper.mjs",
            "browser/tour.test.mjs",
        ] {
            fs::write(tests.join(name), b"")?;
        }
        assert_eq!(
            dashboard_tests(dir.path(), Part::WHOLE)?,
            [
                "web-dashboard/tests/alpine.test.mjs",
                "web-dashboard/tests/worlds.test.mjs"
            ]
        );
        Ok(())
    }

    #[test]
    fn the_parts_together_list_every_dashboard_test_of_this_checkout_once() -> Result<()> {
        let root = crate::find_repo_root()?;
        let whole = dashboard_tests(&root, Part::WHOLE)?;
        assert!(whole.len() > 100, "{} dashboard tests", whole.len());
        for parts in 2..=4 {
            let mut listed = Vec::new();
            for number in 1..=parts {
                listed.extend(dashboard_tests(
                    &root,
                    Part::parse(&format!("{number}/{parts}"))?,
                )?);
            }
            listed.sort();
            assert_eq!(listed, whole, "{parts} parts");
        }
        Ok(())
    }

    use base64::Engine as _;

    const NAMED_WASM: [u8; 19] = [
        0, 97, 115, 109, 1, 0, 0, 0, 0, 5, 4, b'n', b'a', b'm', b'e', 0, 2, 1, b'x',
    ];

    fn inlined_module(runtime: &str) -> Vec<u8> {
        let encoded = runtime
            .split("atob('")
            .nth(1)
            .and_then(|rest| rest.split('\'').next())
            .expect("an inlined module");
        base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .expect("base64")
    }

    #[test]
    fn the_worker_runtime_is_its_glue_then_the_inlined_module() {
        let runtime = sw_runtime("let wasm_bindgen = 1;\n\n", &NAMED_WASM);
        assert!(runtime.starts_with("// The dashboard's service worker runtime: GENERATED"));
        let glue = runtime.find("let wasm_bindgen = 1;\n").expect("glue");
        let decoder = runtime
            .find(&format!("function {SW_MODULE_FN}() {{"))
            .expect("decoder");
        assert!(glue < decoder, "the glue comes first");
        assert_eq!(inlined_module(&runtime), NAMED_WASM);
        assert!(runtime.ends_with("return bytes;\n}\n"));
        assert!(runtime.is_ascii(), "the runtime is plain ASCII");
    }

    #[test]
    fn the_worker_runtime_is_rendered_from_the_worker_build() {
        let root = tempfile::tempdir().expect("fixture");
        assert!(read_sw_runtime(root.path()).is_err());
        let pkg = root.path().join(SW_CRATE).join("pkg");
        fs::create_dir_all(&pkg).expect("fixture");
        fs::write(pkg.join("aac_sw.js"), "let wasm_bindgen;\n").expect("fixture");
        fs::write(pkg.join("aac_sw_bg.wasm"), NAMED_WASM).expect("fixture");
        let runtime = String::from_utf8(read_sw_runtime(root.path()).expect("worker build"))
            .expect("runtime");
        assert!(runtime.contains("let wasm_bindgen;\n"));
        assert_eq!(
            inlined_module(&runtime),
            strip_names(&NAMED_WASM).expect("strip")
        );
        let list = precache_list(&["sw.js".into(), SW_RUNTIME.into(), "a.mjs".into()], b"");
        assert_eq!(list.last().map(String::as_str), Some("/a.mjs"));
        assert!(!list.iter().any(|a| a.contains("sw")));
    }

    #[test]
    fn lock_wait_keeps_the_default_and_accepts_an_explicit_budget() {
        use std::time::Duration;
        for invalid in [None, Some(""), Some("-5"), Some("junk"), Some("1e40")] {
            assert_eq!(lock_wait(invalid), Duration::from_secs(600));
        }
        assert_eq!(lock_wait(Some("0")), Duration::ZERO);
        assert_eq!(lock_wait(Some("30.5")), Duration::from_millis(30_500));
    }

    #[test]
    fn build_lock_retries_and_notices_once_per_minute() {
        use std::{cell::Cell, time::Duration};
        let elapsed = Cell::new(Duration::ZERO);
        let mut attempts = 0;
        let mut notices = Vec::new();
        let acquired = wait_for_build_lock_with(
            Duration::from_secs(126),
            || {
                attempts += 1;
                Ok((elapsed.get().as_secs() == 123).then_some("owner"))
            },
            || elapsed.get(),
            |delay| elapsed.set(elapsed.get() + delay),
            |time| notices.push(time.as_secs()),
        )
        .expect("lock became available");
        assert_eq!(acquired, "owner");
        assert_eq!(attempts, 42);
        assert_eq!(notices, [60, 120]);
    }

    #[test]
    fn lock_timeout_preserves_the_live_owner_record() {
        use std::{cell::Cell, time::Duration};
        let fixture = tempfile::tempdir().expect("lock directory");
        let path = fixture.path().join("owner");
        let _owner = try_owner_file(&path, 0).expect("lock").expect("new owner");
        let record = fs::read(&path).expect("owner record");
        let elapsed = Cell::new(Duration::ZERO);
        let result = wait_for_build_lock_with(
            Duration::from_secs(5),
            || try_owner_file(&path, elapsed.get().as_millis() as u64),
            || elapsed.get(),
            |delay| elapsed.set(elapsed.get() + delay),
            |_| panic!("no notice is due"),
        );
        assert!(matches!(result, Err(error) if error.to_string().contains("lane busy")));
        assert_eq!(elapsed.get(), Duration::from_secs(5));
        assert_eq!(fs::read(&path).expect("unchanged owner record"), record);
    }

    #[test]
    fn ui_build_requires_the_pinned_rust_patch() {
        for version in ["rustc 1.98.9", "rustc 1.99.0"] {
            assert!(
                require_rust_version(version)
                    .expect_err(version)
                    .to_string()
                    .contains("1.99.1"),
                "{version}"
            );
        }
        for version in ["rustc 1.99.1 (fixture)", "rustc 1.100.0", "rustc 2.0.0"] {
            require_rust_version(version).expect(version);
        }
    }

    #[test]
    fn browser_tools_are_checked_in_the_pinned_crate_before_packaging() {
        let fixture = tempfile::tempdir().expect("fixture");
        let crate_dir = fixture.path();
        for (wasm_version, wasm_target, expected) in [
            ("0.15.1", true, None),
            ("0.14.0", true, Some("requires wasm-pack 0.15.1")),
            (
                "0.15.1",
                false,
                Some("rustup target add wasm32-unknown-unknown"),
            ),
        ] {
            let mut seen = Vec::new();
            let result = require_browser_toolchain(crate_dir, |command| {
                assert_eq!(command.get_current_dir(), Some(crate_dir));
                let name = Path::new(command.get_program())
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .expect("tool name");
                let args = command.get_args().collect::<Vec<_>>();
                seen.push(name.to_owned());
                match name {
                    "rustc" => {
                        assert_eq!(args, ["--version"]);
                        Ok("rustc 1.99.1 (fixture)".to_string())
                    }
                    "rustup" => {
                        assert_eq!(args, ["target", "list", "--installed"]);
                        Ok(if wasm_target {
                            "wasm32-unknown-unknown\nx86_64-unknown-linux-gnu"
                        } else {
                            "x86_64-unknown-linux-gnu"
                        }
                        .to_string())
                    }
                    "wasm-pack" => {
                        assert_eq!(args, ["--version"]);
                        Ok(format!("wasm-pack {wasm_version}\n"))
                    }
                    _ => panic!("unexpected tool: {name}"),
                }
            });
            if let Some(expected) = expected {
                let error = result.expect_err("refuse incomplete toolchain").to_string();
                assert!(error.contains(expected), "{error}");
            } else {
                result.expect("pinned toolchain");
            }
            assert_eq!(
                seen,
                if wasm_target {
                    &["rustc", "rustup", "wasm-pack"][..]
                } else {
                    &["rustc", "rustup"][..]
                }
            );
        }
    }

    const EMBEDDED_TABLES: &[&str] = &[
        "config/tables/antigravity-columns.json",
        "config/tables/cursor-plans.json",
        "config/tables/app-updates-legacy.json",
        "crates/aac-views/src/pricing/data.json",
        "config/words/transport.json",
        "config/words/claude-open.json",
    ];

    fn tables_checkout() -> PathBuf {
        let root = tempfile::Builder::new()
            .prefix("aac-ui-tables-")
            .tempdir()
            .expect("fixture")
            .keep();
        fs::create_dir_all(root.join("web-dashboard/leptos")).expect("fixture");
        for table in EMBEDDED_TABLES {
            let path = root.join(table);
            fs::create_dir_all(path.parent().expect("fixture")).expect("fixture");
            fs::write(&path, b"{}").expect("fixture");
        }
        root
    }

    #[test]
    fn every_embedded_table_alone_rolls_the_source_stamp() {
        let root = tables_checkout();
        let base = leptos_fingerprint(&root).expect("fingerprint");
        let inputs = leptos_inputs();
        for table in EMBEDDED_TABLES {
            assert_eq!(
                inputs
                    .iter()
                    .filter(|input| input.as_str() == *table)
                    .count(),
                1,
                "{table} must appear once in the input list"
            );
            let path = root.join(table);
            let original = fs::read(&path).expect("fixture");
            fs::write(&path, b"{\"changed\":true}").expect("fixture");
            let changed = leptos_fingerprint(&root).expect("fingerprint");
            assert_ne!(
                changed["sha256"], base["sha256"],
                "{table} must roll the source stamp"
            );
            assert_eq!(changed["files"], base["files"], "{table} changed the count");
            fs::write(&path, &original).expect("fixture");
            assert_eq!(
                leptos_fingerprint(&root).expect("fingerprint"),
                base,
                "{table} restored"
            );
        }
        fs::remove_dir_all(&root).expect("fixture");
    }

    #[test]
    fn the_workspace_toolchain_and_claude_open_words_each_roll_the_source_stamp() {
        let fixture = tempfile::tempdir().expect("fixture");
        let root = fixture.path();
        fs::create_dir_all(root.join("web-dashboard/leptos")).expect("Leptos input root");
        for (relative, original, changed) in [
            (
                "rust-toolchain.toml",
                "[toolchain]\nchannel = '1.99.1'",
                "[toolchain]\nchannel = '1.99.2'",
            ),
            (
                "config/words/claude-open.json",
                "{\"label\":\"Open\"}",
                "{\"label\":\"Continue\"}",
            ),
        ] {
            let file = root.join(relative);
            fs::create_dir_all(file.parent().expect("parent")).expect("fixture directory");
            fs::write(&file, original).expect("original input");
            let baseline = leptos_fingerprint(root).expect("baseline");
            fs::write(&file, changed).expect("changed input");
            let updated = leptos_fingerprint(root).expect("updated fingerprint");
            assert_ne!(baseline["sha256"], updated["sha256"], "{relative}");
            assert_eq!(baseline["files"], updated["files"], "{relative}");
        }
    }

    #[test]
    fn the_transport_words_alone_roll_the_source_stamp() {
        let root = tables_checkout();
        let words = root.join("config/words/transport.json");
        fs::create_dir_all(words.parent().expect("fixture")).expect("fixture");
        fs::write(&words, br#"{"labels":{"https":"HTTPS to {host}"}}"#).expect("fixture");
        let base = leptos_fingerprint(&root).expect("fingerprint");
        fs::write(
            &words,
            br#"{"labels":{"https":"HTTPS connection to {host}"}}"#,
        )
        .expect("fixture");
        let changed = leptos_fingerprint(&root).expect("fingerprint");
        assert_ne!(
            changed["sha256"], base["sha256"],
            "config/words/transport.json must roll the source stamp"
        );
        fs::remove_dir_all(&root).expect("fixture");
    }

    #[test]
    fn every_file_the_runtime_compiles_in_is_a_build_input() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("checkout");
        let krate = repo.join("web-dashboard/leptos");
        let inputs = leptos_inputs();
        let mut outside = Vec::new();
        for rel in list_files(&krate.join("src")).expect("sources") {
            if !rel.ends_with(".rs") {
                continue;
            }
            if rel.ends_with("tests.rs") {
                continue;
            }
            let file = krate.join("src").join(&rel);
            let text = fs::read_to_string(&file).expect("source");
            let text = &text[..text.find("#[cfg(test)]").unwrap_or(text.len())];
            for macro_name in ["include_str!(", "include_bytes!("] {
                for (at, _) in text.match_indices(macro_name) {
                    let rest = text[at + macro_name.len()..].trim_start();
                    let Some(rest) = rest.strip_prefix('"') else {
                        continue;
                    };
                    let Some(end) = rest.find('"') else { continue };
                    let target = file
                        .parent()
                        .expect("source dir")
                        .join(&rest[..end])
                        .canonicalize()
                        .unwrap_or_else(|e| panic!("{rel} embeds {}: {e}", &rest[..end]));
                    if target.starts_with(&krate) {
                        continue;
                    }
                    let relative = target
                        .strip_prefix(&repo)
                        .expect("inside the checkout")
                        .to_string_lossy()
                        .replace('\\', "/");
                    outside.push((rel.clone(), relative));
                }
            }
        }
        assert!(
            outside
                .iter()
                .any(|(_, path)| path == "web-dashboard/public/computers.json"),
            "the scan sees the runtime's embedded files: {outside:?}"
        );
        for (source, path) in outside {
            assert!(
                inputs
                    .iter()
                    .any(|input| path == *input || path.starts_with(&format!("{input}/"))),
                "{source} compiles in {path}, which is not a build input"
            );
        }
    }
}
