//! Packaged Leptos payload verification, independent of Node.
use crate::{
    build::{Result, read_json, sha},
    ui,
};
use aac_sw::policy::{is_scene_file, page_identity};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::Path,
};
fn require(ok: bool, message: &str) -> Result<()> {
    if ok { Ok(()) } else { Err(message.into()) }
}
fn hex(value: &Value, n: usize) -> bool {
    value.as_str().is_some_and(|s| {
        s.len() == n
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}
fn positive(v: &Value) -> bool {
    v.as_u64()
        .is_some_and(|n| n > 0 && n <= 9_007_199_254_740_991)
}
/// Whether a manifest path stays inside its package directory.
///
/// A single trailing slash names that directory (`dist/`, `scripts/`), which is how `package.json`
/// `files` lists packaged folders; the slash is dropped before the segments are checked, so `..`,
/// absolute paths, backslashes and empty segments stay refused. No platform root names a packaged
/// file either: a drive prefix (`C:`, `C:/x/`, `c:x`) is refused as a spelling, and a UNC or device
/// prefix (`\\server\x`, `\\?\C:\`) carries the backslash the same check refuses.
pub fn safe_path(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 512
        && !v.starts_with('/')
        && !v.contains(['\\', '\0'])
        && !drive_prefix(v)
        && v.strip_suffix('/')
            .unwrap_or(v)
            .split('/')
            .all(|s| !["", ".", ".."].contains(&s))
}
fn drive_prefix(v: &str) -> bool {
    let b = v.as_bytes();
    b.len() > 1 && b[0].is_ascii_alphabetic() && b[1] == b':'
}
fn gzip(bytes: &[u8]) -> Result<usize> {
    let mut encoder = flate2::Compress::new(flate2::Compression::default(), false);
    let mut compressed = Vec::with_capacity(bytes.len() + bytes.len() / 1000 + 128);
    let status = encoder.compress_vec(bytes, &mut compressed, flate2::FlushCompress::Finish)?;
    if status != flate2::Status::StreamEnd {
        return Err("gzip size calculation did not finish".into());
    }
    Ok(compressed.len() + 18)
}
fn modes(_dir: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        let dir = _dir;
        use std::os::unix::fs::PermissionsExt;
        require(
            fs::metadata(dir)?.permissions().mode() & 0o777 == 0o755,
            "Packaged dashboard folders must be 0755 and files 0644.",
        )?;
        for entry in fs::read_dir(dir)? {
            let e = entry?;
            if e.file_type()?.is_dir() {
                modes(&e.path())?;
            } else {
                require(
                    fs::symlink_metadata(e.path())?.permissions().mode() & 0o777 == 0o644,
                    "Packaged dashboard folders must be 0755 and files 0644.",
                )?;
            }
        }
    }
    Ok(())
}
fn verify_recordings(
    dir: &Path,
    page: &str,
    originals: &[String],
    modules: &mut BTreeMap<String, usize>,
) -> Result<()> {
    let marker = page.contains("aac-landscape-recordings");
    let media: Vec<_> = originals.iter().filter(|f| f.ends_with(".mp3")).collect();
    let Some(script) = modules.keys().find(|f| f.ends_with("/acoustics.mjs")) else {
        return require(
            !marker && media.is_empty(),
            "Unexpected landscape recordings.",
        );
    };
    let source = fs::read_to_string(dir.join(script))?;
    if !marker && media.is_empty() && !source.contains(".mp3") {
        return Ok(());
    }
    let count = ui::sound_files().count();
    require(
        marker && media.len() == count && page.matches(".mp3\"").count() == count,
        "Incomplete landscape recording manifest.",
    )?;
    ui::check_recording_urls(&source, media.iter().copied())?;
    let mut total = 0;
    for (name, limit) in ui::sound_files() {
        let suffix = format!("/{name}");
        let path = media
            .iter()
            .copied()
            .find(|f| f.ends_with(&suffix))
            .ok_or("Missing landscape recording.")?;
        let bytes = fs::read(dir.join(path))?;
        let quoted = format!("\"/{path}\"");
        require(
            bytes.len() >= 1024
                && bytes.len() <= limit
                && *path == ui::recording_path(&name, &bytes)
                && page.matches(&quoted).count() == 1,
            &format!("Invalid landscape recording: {path}."),
        )?;
        total += bytes.len();
        modules.insert(path.clone(), limit);
    }
    require(
        total <= ui::RECORDING_LIMIT,
        "Landscape audio exceeds 36 MiB.",
    )
}

fn verify_hologram(
    dir: &Path,
    page: &str,
    originals: &[String],
) -> Result<BTreeMap<String, usize>> {
    let mut modules = BTreeMap::new();
    for (name, budget) in ui::HOLOGRAM_MODULES {
        let suffix = format!("/{name}.mjs");
        for path in originals.iter().filter(|path| path.ends_with(&suffix)) {
            let source = fs::read_to_string(dir.join(path))?;
            require(
                !source.is_empty()
                    && !source.contains("WebAssembly")
                    && !source.contains(".wasm")
                    && *path == ui::hologram_path(name, source.as_bytes())
                    && page.matches(&format!("'/{path}'")).count() == 1
                    && (name != "detector" || source.contains("export function aacHologramModel(")),
                &format!("Invalid content-addressed hologram module: {path}."),
            )?;
            modules.insert(path.clone(), budget);
        }
        require(
            modules
                .keys()
                .filter(|path| path.ends_with(&suffix))
                .count()
                <= 1,
            "Duplicate hologram module.",
        )?;
    }
    if !modules.is_empty() || page.contains("aacLoadHologram") || page.contains("aacLoadDetector") {
        require(
            modules.len() == ui::HOLOGRAM_MODULES.len()
                && page.contains("window.aacLoadHologram")
                && page.contains("window.aacLoadLandscapes")
                && page.contains("window.aacLoadScenery")
                && page.contains("window.aacLoadAcoustics")
                && page.contains("window.aacLoadDetector")
                && page.contains("window.aacHologramModel"),
            "Missing packaged hologram loaders or modules.",
        )?;
    }
    verify_recordings(dir, page, originals, &mut modules)?;
    require(
        originals
            .iter()
            .filter(|path| is_scene_file(&format!("/{path}")))
            .eq(modules.keys()),
        "A packaged module is neither installed nor one of the hologram's.",
    )?;
    Ok(modules)
}

/// Verify the complete packaged Leptos payload and gzip budgets.
pub fn verify(dir: &Path) -> Result<Value> {
    let m = read_json(&dir.join("ui-build-manifest.json"))?;
    let id = m["buildId"].as_str().unwrap_or("");
    let shell = m["shellBuildId"].as_str().unwrap_or("");
    require(
        m["schemaVersion"] == 3,
        &format!(
            "The packaged dashboard manifest is schemaVersion {}, not 3. Rebuild the dashboard.",
            m["schemaVersion"]
        ),
    )?;
    require(
        m["framework"] == "leptos"
            && m["version"] == ui::LEPTOS_VERSION
            && m["target"] == "wasm32-unknown-unknown"
            && m["entry"] == "app/index.html"
            && hex(&m["source"]["sha256"], 64)
            && positive(&m["source"]["files"])
            && hex(&m["buildId"], 12)
            && hex(&m["shellBuildId"], 12)
            && hex(&m["shell"]["sha256"], 64)
            && positive(&m["shell"]["files"])
            && m["shell"]["sha256"]
                .as_str()
                .is_some_and(|s| s.starts_with(shell))
            && m["wasm"]["path"] == format!("pkg/{id}/aac_web_bg.wasm"),
        "The packaged dashboard must be Leptos 0.9.0-rc1 for WebAssembly.",
    )?;
    for file in [
        "app/index.html",
        "app/app.css",
        "app/MartianMono.ttf",
        "app/OFL-MartianMono.txt",
        &format!("pkg/{id}/aac_web.js"),
    ] {
        require(
            dir.join(file).exists(),
            &format!("Missing browser asset: {file}."),
        )?;
    }
    for f in ["pkg/aac_web.js", "pkg/aac_web_bg.wasm"] {
        require(
            !dir.join(f).exists(),
            "The packaged dashboard must not keep an unversioned WebAssembly runtime.",
        )?;
    }
    let files = ui::list_files(dir)?;
    let retired = ["index.html", "renderer.mjs", "shell-frame.mjs"]
        .into_iter()
        .find(|f| dir.join(f).exists())
        .map(str::to_owned)
        .or_else(|| {
            files
                .iter()
                .find(|f| f.starts_with("pkg/") && f.contains("ccs_account_dashboard"))
                .cloned()
        });
    if let Some(f) = retired {
        return Err(
            format!("The packaged dashboard still carries the retired Slint app: {f}.").into(),
        );
    }
    require(
        dir.join("bridge.js").exists(),
        "Missing browser asset: bridge.js.",
    )?;
    let found = sha(&fs::read(dir.join("bridge.js"))?);
    let pinned = "a38ef887dc3d89c2657765705b4c30503f64ea1d729cc57d20337839b682854c";
    require(
        found == pinned,
        &format!(
            "The packaged bridge.js must be the classic page's upgrade module byte for byte (sha256 {pinned}), not the retired bridge or an edited copy (found {found})."
        ),
    )?;
    let wasm = fs::read(dir.join(format!("pkg/{id}/aac_web_bg.wasm")))?;
    let hash = sha(&wasm);
    require(
        wasm.starts_with(&[0, 97, 115, 109, 1, 0, 0, 0])
            && m["wasm"]["bytes"] == wasm.len()
            && m["wasm"]["sha256"] == hash
            && hash.starts_with(id),
        "The packaged WebAssembly binary does not match its build manifest.",
    )?;
    let page = fs::read_to_string(dir.join("app/index.html"))?;
    require(
        ui::runtime_first(&page, id)
            && page.contains(&format!("/pkg/{id}/aac_web_bg.wasm"))
            && !page.contains("{{PKG}}")
            && !ui::HOLOGRAM_MODULES
                .iter()
                .any(|(name, _)| page.contains(&format!("{{{{{}}}}}", name.to_uppercase())))
            && !page.contains("{{CSS}}")
            && !page.contains("{{RECORDINGS}}"),
        "The packaged app/index.html must start the versioned WebAssembly runtime.",
    )?;
    for f in ["sw.js", ui::SW_RUNTIME] {
        require(
            dir.join(f).exists(),
            &format!("Missing browser asset: {f}."),
        )?;
    }
    let sw = fs::read_to_string(dir.join("sw.js"))?;
    require(
        sw.matches(&format!("'{shell}'")).count() == 1 && !sw.contains("__AAC_BUILD_ID__"),
        "The packaged sw.js must carry the stamped shell build id.",
    )?;
    require(
        page_identity(&page).is_some_and(|id| sw.matches(&format!("'{id}'")).count() == 1),
        "The packaged sw.js must carry the identity of the packaged page.",
    )?;
    let web = read_json(&dir.join("manifest.webmanifest")).unwrap_or(Value::Null);
    require(
        web["name"] == "AI Account Center"
            && web["short_name"] == "AAC"
            && web["start_url"] == "/"
            && web["display"] == "standalone"
            && web["icons"].as_array().is_some_and(|a| !a.is_empty()),
        "The packaged manifest.webmanifest is not installable.",
    )?;
    for icon in web["icons"].as_array().ok_or("icons")? {
        let src = icon["src"].as_str().unwrap_or("");
        let rel = src.trim_start_matches('/');
        require(
            icon["sizes"].as_str().is_some_and(|s| !s.is_empty()) && safe_path(rel),
            "The packaged manifest.webmanifest names an icon that is not served.",
        )?;
        require(
            dir.join(rel).exists(),
            &format!("Missing browser asset: {src}."),
        )?;
    }
    let originals: Vec<String> = files
        .iter()
        .filter(|f| !f.ends_with(".br") && !f.ends_with(".gz"))
        .cloned()
        .collect();
    require(
        originals
            .iter()
            .filter(|path| path.ends_with(".wasm"))
            .count()
            == 1,
        "The dashboard must ship only its WebAssembly runtime.",
    )?;
    let lazy = verify_hologram(dir, &page, &originals)?;
    let expected = ui::precache_list(&originals, &fs::read(dir.join("app/app.css"))?);
    let marker = "var PRECACHE = ";
    let stamped = sw
        .find(marker)
        .and_then(|i| sw[i + marker.len()..].split(';').next())
        .and_then(|s| serde_json::from_str::<Vec<String>>(s).ok());
    require(
        stamped.as_ref() == Some(&expected),
        "The packaged sw.js must download the whole app before it replaces an installed copy.",
    )?;
    verify_precompressed(dir, &m, &files)?;
    modes(dir)?;
    for (f, max) in [
        ("app/index.html".to_owned(), 64 * 1024),
        ("app/app.css".into(), 256 * 1024),
        ("app/MartianMono.ttf".into(), 128 * 1024),
        (format!("pkg/{id}/aac_web.js"), 512 * 1024),
        (format!("pkg/{id}/aac_web_bg.wasm"), 3 * 1024 * 1024),
        ("status-bar.css".into(), 32 * 1024),
    ] {
        let n = gzip(&fs::read(dir.join(&f))?)?;
        require(
            n <= max,
            &format!("Bundle entry too large: {f} {n} bytes gzipped (max: {max} bytes)."),
        )?;
    }
    let mut total = 0;
    let mut install = 0;
    for f in &originals {
        let bytes = gzip(&fs::read(dir.join(f))?)?;
        let requests = expected
            .iter()
            .filter(|address| ui::packaged_file(address) == Some(f.as_str()))
            .count();
        let downloads = if let Some(max) = lazy.get(f) {
            require(
                bytes <= *max,
                &format!("Bundle entry too large: {f} {bytes} bytes gzipped (max: {max} bytes)."),
            )?;
            requests
        } else {
            requests.max(1)
        };
        install += bytes * downloads;
        total += bytes;
    }
    require(
        install <= 4 * 1024 * 1024,
        &format!(
            "Bundle too large: an install downloads {:.1}KB gzipped (max: 4096KB).",
            install as f64 / 1024.0
        ),
    )?;
    read_manifest_payload(dir, &m, &files)?;
    Ok(serde_json::json!({"totalSize":total,"installSize":install,"manifest":m}))
}

pub(crate) fn verify_precompressed(dir: &Path, m: &Value, files: &[String]) -> Result<()> {
    let mismatch = "A precompressed dashboard file does not match its build manifest.";
    let mut listed = BTreeSet::new();
    for e in m["precompressed"].as_array().ok_or(mismatch)? {
        let suffix = match e["encoding"].as_str() {
            Some("br") => ".br",
            Some("gzip") => ".gz",
            _ => return Err(mismatch.into()),
        };
        let path = e["path"].as_str().unwrap_or("");
        let file = e["file"].as_str().unwrap_or("");
        require(
            safe_path(path)
                && file == format!("{path}{suffix}")
                && positive(&e["bytes"])
                && hex(&e["sha256"], 64)
                && listed.insert(file.to_string()),
            mismatch,
        )?;
        let variant = fs::read(dir.join(file))?;
        let original = fs::read(dir.join(path))?;
        let mut decoded = Vec::new();
        let result = if suffix == ".gz" {
            flate2::read::GzDecoder::new(&variant[..]).read_to_end(&mut decoded)
        } else {
            brotli_decompressor::Decompressor::new(&variant[..], 4096).read_to_end(&mut decoded)
        };
        require(
            result.is_ok()
                && decoded == original
                && variant.len() < original.len()
                && e["bytes"] == variant.len()
                && e["sha256"] == sha(&variant),
            mismatch,
        )?;
    }
    for f in files {
        require(
            !(f.ends_with(".br") || f.ends_with(".gz")) || listed.contains(f),
            mismatch,
        )?;
    }
    Ok(())
}

pub(crate) fn read_manifest_payload(
    dir: &Path,
    m: &Value,
    files: &[String],
) -> Result<BTreeMap<String, Vec<u8>>> {
    let unnamed = "The packaged dashboard manifest does not name every packaged file.";
    let mut payload = BTreeMap::new();
    for e in m["files"].as_array().ok_or(unnamed)? {
        let path = e["path"].as_str().unwrap_or("");
        require(
            safe_path(path) && path != "ui-build-manifest.json" && !payload.contains_key(path),
            unnamed,
        )?;
        let bytes = fs::read(dir.join(path))?;
        require(
            e["bytes"].as_u64() == Some(bytes.len() as u64)
                && e["sha256"].as_str() == Some(sha(&bytes).as_str()),
            &format!("A packaged dashboard file does not match its build manifest: {path}."),
        )?;
        payload.insert(path.to_owned(), bytes);
    }
    let packaged = files
        .iter()
        .filter(|f| {
            f.as_str() != "ui-build-manifest.json" && !f.ends_with(".br") && !f.ends_with(".gz")
        })
        .cloned()
        .collect::<BTreeSet<_>>();
    let named = payload.keys().cloned().collect::<BTreeSet<_>>();
    let differ = named
        .symmetric_difference(&packaged)
        .cloned()
        .collect::<Vec<_>>();
    require(
        differ.is_empty(),
        &format!("{unnamed} ({})", differ.join(", ")),
    )?;
    Ok(payload)
}

#[cfg(test)]
mod recordings_tests {
    use super::*;

    #[test]
    fn recording_paths_are_bound_to_the_asset_the_scene_requests_and_the_page_caches() -> Result<()>
    {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let script = "pkg/123456abcdef/acoustics.mjs".to_owned();
        let mut page = String::from("<meta name=\"aac-landscape-recordings\" content='[");
        let mut assets = Vec::new();
        let mut marks = Vec::new();
        for (j, (file, _)) in ui::sound_files().enumerate() {
            let bytes = vec![u8::try_from(j)?; 8192];
            let path = ui::recording_path(&file, &bytes);
            let target = dir.join(&path);
            fs::create_dir_all(target.parent().ok_or("missing output directory")?)?;
            fs::write(target, bytes)?;
            marks.push(format!("\"/{path}\""));
            assets.push(path);
        }
        assert_eq!(assets.len(), 17);
        let source = marks.join(",");
        page.push_str(&source);
        page.push_str("]'>");
        let index = dir.join(&script);
        fs::create_dir_all(index.parent().ok_or("missing output directory")?)?;
        fs::write(&index, &source)?;
        let check = |page: &str, files: &[String]| {
            let mut modules = BTreeMap::from([(script.clone(), 256_000)]);
            verify_recordings(dir, page, files, &mut modules).map(|()| modules.len())
        };
        assert_eq!(check(&page, &assets)?, 18);
        assert!(check(&page, &assets[1..]).is_err());
        assert!(check(&page.replace(&marks[2], &marks[5]), &assets).is_err());
        assert!(check(&page.replace("aac-landscape-recordings", "audio"), &assets).is_err());
        assert!(check("", &[]).is_err());
        fs::write(&index, source.replace(&marks[3], &marks[1]))?;
        assert!(check(&page, &assets).is_err());
        fs::write(&index, source.replace("touch.mp3", "touch.mp3.bak"))?;
        assert!(check(&page, &assets).is_err());
        fs::write(&index, format!("{source},{}", marks[5]))?;
        assert!(check(&page, &assets).is_err());
        fs::write(&index, &source)?;
        fs::write(dir.join(&assets[4]), vec![13; 8192])?;
        assert!(check(&page, &assets).is_err());
        fs::write(&index, "export const sample=0")?;
        assert_eq!(check("", &[])?, 1);
        Ok(())
    }
}
