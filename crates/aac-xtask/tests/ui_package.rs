//! The Rust packager and release verifier run against isolated WebAssembly and shell inputs.
//! The independent fixture captures the legacy builder's output at 05f967a77.
use aac_sw::policy::page_identity;
use aac_xtask::{build, bundle, ui};
use serde_json::{Value, json};
use std::{fs, path::Path};

const WASM_HEADER: [u8; 8] = [0, 97, 115, 109, 1, 0, 0, 0];
const WORKER: &str = "var BUILD_ID = '__AAC_BUILD_ID__';\nvar PRECACHE = [/*__AAC_PRECACHE__*/];\nvar PAGE_ID = '__AAC_PAGE_ID__';";
const PAGE: &str = "<link href='{{CSS}}'><script src='{{PKG}}/aac_web.js' data-aac-page=\"{{PAGE_ID}}\"></script><p>{{PKG}}/aac_web_bg.wasm</p>";
const WORKER_PATH: &str = "web-dashboard/public/sw.js";
const LOCK: &str = concat!(
    "version = 4\n",
    "[[package]]\nname='leptos'\nversion='0.9.0-rc1'\n",
    "[[package]]\nname='wasm-bindgen'\nversion='0.2.130'\n",
    "[[package]]\nname='wasm-bindgen-futures'\nversion='0.4.80'\n",
    "[[package]]\nname='js-sys'\nversion='0.3.107'\n",
    "[[package]]\nname='web-sys'\nversion='0.3.107'\n",
);

fn write(root: &Path, relative: &str, bytes: impl AsRef<[u8]>) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().expect("parent")).expect("directories");
    fs::write(path, bytes).expect("fixture");
}

fn fixture() -> tempfile::TempDir {
    let scratch = tempfile::tempdir().expect("fixture");
    let root = scratch.path();
    let leptos = root.join("web-dashboard/leptos");
    let public = root.join("web-dashboard/public");
    write(
        &leptos,
        "Cargo.toml",
        "[package]\nname='fixture'\nversion='0.1.0'\n",
    );
    write(&leptos, "Cargo.lock", LOCK);
    write(&leptos, "index.html", PAGE);
    write(&leptos, "style/app.css", "body{color:red;}\n".repeat(100));
    for font in ["MartianMono.ttf", "OFL-MartianMono.txt"] {
        write(&leptos, &format!("fonts/{font}"), font);
    }
    let mut wasm = WASM_HEADER.to_vec();
    wasm.extend_from_slice(&[0, 5, 4, b'n', b'a', b'm', b'e']);
    write(&leptos, "pkg/aac_web_bg.wasm", wasm);
    write(
        &leptos,
        "pkg/aac_web.js",
        "export default function(){};\n".repeat(100),
    );
    write(&leptos, "pkg/package.json", "{}");
    write(&leptos, "pkg/.gitignore", "*");
    write(&public, "sw.js", WORKER);
    write(
        root,
        "crates/aac-sw/pkg/aac_sw.js",
        "function initSync() {}",
    );
    write(root, "crates/aac-sw/pkg/aac_sw_bg.wasm", WASM_HEADER);
    write(&public, "a/asset.js", "nested asset\n".repeat(200));
    write(&public, "a.js", "sibling asset\n".repeat(200));
    write(&public, "status-bar.css", "body{}");
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    write(
        &public,
        "bridge.js",
        fs::read(repo.join("web-dashboard/public/bridge.js")).expect("bridge"),
    );
    write(&public, "icons/icon.png", "icon");
    write(
        &public,
        "manifest.webmanifest",
        r#"{"name":"AI Account Center","short_name":"AAC","start_url":"/","display":"standalone","icons":[{"src":"/icons/icon.png","sizes":"192x192"}]}"#,
    );
    scratch
}

fn is_worker(path: &Value) -> bool {
    matches!(
        path.as_str(),
        Some("sw.js" | "sw-route.js" | "sw-runtime.js")
    )
}

#[cfg(unix)]
#[test]
fn ui_build_uses_the_expected_wasm_pack_arguments_and_cache_paths() {
    use std::process::Command;

    let fixture = fixture();
    let root = fixture.path();
    write(root, "Cargo.toml", "[workspace]\n");
    write(root, "config/tables/providers.json", "{}");
    let home = root.join("home");
    let xdg = root.join("xdg-cache");
    let explicit = root.join("explicit wasm target");
    let log = root.join("wasm-pack-log");

    for (tool, script) in [
        ("rustc", "echo 'rustc 1.99.1 (fixture)'"),
        ("rustup", "echo 'wasm32-unknown-unknown'"),
        (
            "wasm-pack",
            r#"
if [ "$1" = '--version' ]; then
    echo 'wasm-pack 0.15.1'
else
    printf '%s\n' "$CARGO_TARGET_DIR" "$@" >> "$WASM_PACK_LOG"
fi"#,
        ),
    ] {
        let bin = root.join("bin");
        fs::create_dir_all(&bin).expect("stub tools");
        aac_test_support::write_executable(
            bin.join(tool),
            format!("#!/bin/sh\nset -eu\n{script}\n"),
            0o700,
        )
        .expect("tool");
    }

    for (cache, target) in [
        (None, None),
        (Some(&xdg), None),
        (Some(&xdg), Some(&explicit)),
    ] {
        let mut build = Command::new(env!("CARGO_BIN_EXE_aac-xtask"));
        build
            .args(["build", "ui"])
            .current_dir(root)
            .env_clear()
            .env("HOME", &home)
            .env("PATH", root.join("bin"))
            .env("WASM_PACK_LOG", &log);
        if let Some(cache) = cache {
            build.env("XDG_CACHE_HOME", cache);
        }
        if let Some(target) = target {
            build.env("CARGO_TARGET_DIR", target);
        }
        let result = build.output().expect("fixture build");
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let calls = fs::read_to_string(&log).expect("wasm-pack calls");
        let checkout = fs::canonicalize(root).expect("absolute checkout path");
        let id = aac_core::sha256_hex(checkout.as_os_str().as_encoded_bytes());
        let expected_target = target.map_or_else(
            || checkout.join("target/aac-ui"),
            |target| target.join(format!("aac-ui-{}", &id[..16])),
        );
        let expected = expected_target.to_string_lossy();
        let leptos = root.join("web-dashboard/leptos");
        let worker = root.join(ui::SW_CRATE);
        let leptos = leptos.to_string_lossy();
        let worker = worker.to_string_lossy();
        assert_eq!(
            calls.lines().collect::<Vec<_>>(),
            [
                expected.as_ref(),
                "build",
                leptos.as_ref(),
                "--release",
                "--target",
                "web",
                "--out-dir",
                "pkg",
                "--out-name",
                "aac_web",
                "--",
                "--locked",
                expected.as_ref(),
                "build",
                worker.as_ref(),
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
            ]
        );
        fs::remove_file(&log).expect("clear calls");
    }
}

#[test]
fn precompression_skips_incompressible_wasm_and_png() {
    let fixture = tempfile::tempdir().expect("assets");
    let root = fixture.path();
    let mut seed = 123_456_789u32;
    let random: Vec<_> = (0..4096)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed >> 24) as u8
        })
        .collect();
    write(root, "incompressible.wasm", random);
    write(root, "image.png", [0; 4096]);
    write(root, "compressible.wasm", [0; 4096]);
    let variants = ui::precompress_ui(root).expect("precompress");
    assert_eq!(variants.len(), 2);
    assert!(
        variants
            .iter()
            .all(|entry| entry["path"] == "compressible.wasm")
    );
}

#[test]
fn precache_matches_the_legacy_pages_and_versioned_public_assets() {
    let files = [
        "sw.js",
        "app/index.html",
        "app/app.css",
        "a.mjs",
        "b.d.ts",
        "z.txt",
        "README.md",
        "a.mjs.gz",
        "a.mjs.br",
    ]
    .map(str::to_string);
    assert_eq!(
        ui::precache_list(&files, b"body{}"),
        [
            "/",
            "/app/home",
            "/app/analytics",
            "/app/accounts",
            "/app/status",
            "/app/scoreboard",
            "/a.mjs",
            "/app/app.css?v=7c98040a5416",
        ]
    );
}

#[test]
fn whole_ui_package_matches_the_legacy_builder() {
    let fixture = fixture();
    let root = fixture.path();
    let output = root.join("dist/ui");
    let original = ui::package_ui(root).expect("package");
    assert_eq!(
        bundle::verify(&output).expect("verify")["manifest"],
        original
    );
    assert_eq!(
        fs::read(root.join(WORKER_PATH)).expect("worker source"),
        WORKER.as_bytes()
    );
    assert!(
        !root
            .join("web-dashboard/public")
            .join(ui::SW_RUNTIME)
            .exists()
    );
    let wasm_path = original["wasm"]["path"].as_str().expect("wasm path");
    assert_eq!(fs::read(output.join(wasm_path)).expect("wasm"), WASM_HEADER);
    assert_eq!(
        fs::read(root.join("web-dashboard/leptos/pkg/aac_web_bg.wasm")).expect("stripped source"),
        WASM_HEADER
    );

    let rows = original["precompressed"].as_array().expect("variants");
    for row in rows {
        let variant = fs::read(output.join(row["file"].as_str().expect("path"))).expect("variant");
        assert_eq!(
            variant.len(),
            row["bytes"].as_u64().expect("bytes") as usize
        );
        assert_eq!(build::sha(&variant), row["sha256"]);
    }
    let page = fs::read_to_string(output.join("app/index.html")).expect("page");
    let id = page_identity(&page).expect("page identity");
    let legacy_page = page.replace(&format!(" data-aac-page=\"{id}\""), "");
    let source = root.join("web-dashboard/leptos/index.html");
    let legacy_source = PAGE.replace(" data-aac-page=\"{{PAGE_ID}}\"", "");
    fs::write(&source, legacy_source).expect("legacy page source");
    let mut stable = original.clone();
    stable["source"] = ui::leptos_fingerprint(root).expect("legacy source");
    fs::write(&source, PAGE).expect("page source");
    let row = stable["files"]
        .as_array_mut()
        .and_then(|rows| rows.iter_mut().find(|row| row["path"] == "app/index.html"))
        .expect("page row");
    row["bytes"] = json!(legacy_page.len());
    row["sha256"] = json!(build::sha(legacy_page.as_bytes()));
    stable.as_object_mut().expect("manifest").remove("shell");
    stable
        .as_object_mut()
        .expect("manifest")
        .remove("shellBuildId");
    stable["files"]
        .as_array_mut()
        .expect("files")
        .retain(|row| !is_worker(&row["path"]));
    stable["precompressed"] = json!(
        rows.iter()
            .filter(|row| !is_worker(&row["path"]))
            .map(|row| {
                json!({"path":row["path"],"encoding":row["encoding"],"file":row["file"]})
            })
            .collect::<Vec<_>>()
    );
    let oracle: Value =
        serde_json::from_str(include_str!("fixtures/build-oracle.json")).expect("legacy output");
    assert_eq!(stable, oracle["ui"]);

    let next = ui::package_ui(root).expect("package again");
    assert_eq!(
        next, original,
        "the same inputs reproduce every file and compression variant"
    );
    assert_eq!(
        bundle::verify(&output).expect("verify again")["manifest"],
        next
    );
}

#[test]
fn packaging_removes_a_legacy_source_runtime_without_changing_the_package() {
    let fixture = fixture();
    let root = fixture.path();
    let original = ui::package_ui(root).expect("package");
    let legacy = root.join("web-dashboard/public").join(ui::SW_RUNTIME);
    fs::write(&legacy, b"stale runtime").expect("old generated copy");
    ui::validate_stamps(root).expect("validate the shipped runtime with a stale source copy");
    assert_eq!(ui::package_ui(root).expect("package again"), original);
    assert!(!legacy.exists());
}

#[test]
fn shell_changes_roll_the_worker_while_the_runtime_stays_addressed_by_wasm() {
    let fixture = fixture();
    let root = fixture.path();
    let old = ui::package_ui(root).expect("first build");
    let worker = root.join("dist/ui/sw.js");
    let old_worker = fs::read(&worker).expect("previous worker");
    write(root, "web-dashboard/public/a.js", "changed public module");
    let edited = ui::package_ui(root).expect("module edit");
    assert_eq!(old["buildId"], edited["buildId"]);
    assert_ne!(old["shellBuildId"], edited["shellBuildId"]);
    let edited_worker = fs::read(&worker).expect("new worker");
    assert_ne!(old_worker, edited_worker);

    write(
        root,
        "web-dashboard/leptos/style/app.css",
        "body{color:black}",
    );
    let edited_css = ui::package_ui(root).expect("stylesheet edit");
    assert_eq!(edited["buildId"], edited_css["buildId"]);
    assert_ne!(edited["shellBuildId"], edited_css["shellBuildId"]);
    assert_ne!(edited_worker, fs::read(worker).expect("new worker"));
}

#[test]
fn hologram_bundles_are_lazy_content_addressed_and_verified_without_installed_packages() {
    let fixture = fixture();
    let root = fixture.path();
    let output = root.join("dist/ui");
    write(
        root,
        "scripts/bundle-hologram.mjs",
        include_bytes!("../../../scripts/bundle-hologram.mjs"),
    );
    write(
        root,
        "web-dashboard/leptos/index.html",
        include_bytes!("../../../web-dashboard/leptos/index.html"),
    );
    let source = root.join("web-dashboard/hologram");
    write(&source, "index.js", "export const render = () => 1;");
    write(
        &source,
        "landscapes.js",
        "export const bindScenery = () => 1;",
    );
    let mut recordings = Vec::new();
    for kind in [
        "skyline", "columns", "ribbon", "heat", "stack", "deck", "ring", "beams",
    ] {
        recordings.extend([format!("score-{kind}.mp3"), format!("field-{kind}.mp3")]);
    }
    recordings.push("touch.mp3".to_owned());
    let mut addresses = Vec::new();
    for name in &recordings {
        let bytes = name.repeat(128);
        write(&source, &format!("recordings/{name}"), &bytes);
        addresses.push(format!(
            "/pkg/{}/{name}",
            &build::sha(bytes.as_bytes())[..12]
        ));
    }
    write(
        &source,
        "audio.js",
        format!("export const soundscape = () => {};", json!(addresses)),
    );
    write(&source, "worlds/artwork.js", "export const artwork = {};");
    write(
        &source,
        "worlds/sculpture-format.js",
        include_bytes!("../../../web-dashboard/hologram/worlds/sculpture-format.js"),
    );
    write(&source, "stage.js", "export const createStage = () => 1;");
    write(
        &source,
        "scenery.js",
        include_bytes!("../../../web-dashboard/hologram/scenery.js"),
    );
    write(
        &source,
        "detector.js",
        "export const createDetector = () => 2;",
    );
    for model in ["detector", "landmarks"] {
        let folder = source.join("models").join(model);
        write(
            &folder,
            "model.json",
            r#"{"modelTopology":{},"weightsManifest":[{"paths":["weights.bin"],"weights":[{"dtype":"float32","shape":[1]}]}]}"#,
        );
        write(&folder, "weights.bin", [1, 2, 3, 4]);
    }
    let build = || {
        let manifest = ui::package_ui(root).expect("bundle");
        bundle::verify(&output).expect("verify");
        ui::validate_stamps(root).expect("validate without node_modules");
        let worker = fs::read_to_string(output.join("sw.js")).expect("worker");
        let page = fs::read_to_string(output.join("app/index.html")).expect("page");
        for path in &addresses {
            assert!(!worker.contains(path));
            assert!(page.contains(path));
            assert!(!page.contains(&format!("href=\"{path}\"")));
            assert!(output.join(&path[1..]).is_file());
        }
        let paths = ["hologram", "detector", "landscapes", "scenery", "acoustics"].map(|name| {
            let file = manifest["files"]
                .as_array()
                .expect("files")
                .iter()
                .filter_map(|row| row["path"].as_str())
                .find(|path| path.ends_with(&format!("/{name}.mjs")))
                .expect("module");
            let hash = build::sha(&fs::read(output.join(file)).expect("bundled module"));
            assert_eq!(file, format!("pkg/{}/{name}.mjs", &hash[..12]));
            assert!(!worker.contains(file));
            assert!(page.contains(file));
            assert!(!page.contains(&format!("href=\"/{file}\"")));
            file.to_string()
        });
        (manifest, paths)
    };
    let original = build();
    assert_eq!(build(), original);
    let index = "web-dashboard/leptos/index.html";
    let page = fs::read_to_string(root.join(index)).expect("template");
    let meta = r#"<meta name="aac-landscape-recordings" content='{{RECORDINGS}}' />"#;
    let reordered = format!("{meta}{}", page.replace(meta, ""));
    write(root, index, reordered);
    let error = ui::package_ui(root).expect_err("the music must not replace the runtime ID");
    assert!(error.to_string().contains("first package URL"), "{error}");
    bundle::verify(&output).expect("rejected page keeps working package");
    write(root, index, page);
    let path = &addresses[0][1..];
    let music = fs::read(output.join(path)).expect("packaged song");
    write(&output, path, vec![0; music.len()]);
    assert!(bundle::verify(&output).is_err());
    write(&output, path, music);
    let recording = format!("recordings/{}", recordings[0]);
    write(&source, &recording, vec![1; 2048]);
    assert!(ui::validate_stamps(root).is_err());
    assert!(ui::package_ui(root).is_err());
    bundle::verify(&output).expect("unchanged audio on a failed replacement");
    write(&source, &recording, recordings[0].repeat(128));
    let shard = "models/landmarks/weights.bin";
    write(&source, shard, [4, 3, 2, 1]);
    assert!(ui::validate_stamps(root).is_err());
    let updated = build();
    assert_eq!(original.0["buildId"], updated.0["buildId"]);
    assert_ne!(original.0["shellBuildId"], updated.0["shellBuildId"]);
    assert_eq!(original.1[0], updated.1[0]);
    assert_ne!(original.1[1], updated.1[1]);
    let size = |name: &str| {
        bundle::verify(&output).expect("verify")[name]
            .as_u64()
            .expect("size")
    };
    let (total, install) = (size("totalSize"), size("installSize"));
    let text: String = (0..1024_u32)
        .map(|n| build::sha(&n.to_le_bytes()))
        .collect();
    let scene = format!("export const render = () => '{text}';");
    write(&source, "index.js", scene);
    let updated = build();
    assert!(size("totalSize") > total + 30_000);
    assert!(size("installSize") < install + 1_000);
    write(&source, shard, [1]);
    assert!(ui::package_ui(root).is_err());
    bundle::verify(&output).expect("failed bundle keeps previous copy");
    write(&source, shard, [4, 3, 2, 1]);
    ui::validate_stamps(root).expect("source restored");
    write(&output, &updated.1[1], "export default 1;");
    assert!(bundle::verify(&output).is_err());
    assert!(ui::validate_stamps(root).is_err());
}

#[test]
fn invalid_build_inputs_preserve_the_existing_package() {
    for (relative, bad, diagnostic) in [
        (
            "web-dashboard/leptos/index.html",
            "a page without a runtime",
            "page template",
        ),
        (
            WORKER_PATH,
            "var BUILD_ID = 'already-stamped';",
            "placeholder exactly once",
        ),
        (
            "web-dashboard/leptos/index.html",
            "<link href='{{CSS}}'><script src='{{PKG}}/aac_web.js'></script>",
            "carry its identity",
        ),
        (
            "web-dashboard/leptos/pkg/aac_web_bg.wasm",
            "invalid wasm",
            "valid WebAssembly",
        ),
    ] {
        let fixture = fixture();
        let root = fixture.path();
        write(root, "dist/ui/previous", "existing");
        write(root, relative, bad);
        let error = ui::package_ui(root).expect_err("must refuse the broken input");
        assert!(error.to_string().contains(diagnostic), "{error}");
        assert_eq!(
            fs::read_to_string(root.join("dist/ui/previous")).expect("previous build"),
            "existing"
        );
    }
}

#[test]
fn packaging_a_fixture_without_a_worker_does_not_create_one() {
    let fixture = fixture();
    let root = fixture.path();
    fs::remove_file(root.join(WORKER_PATH)).expect("remove source worker");
    let manifest = ui::package_ui(root).expect("package");
    assert_eq!(manifest["buildId"].as_str().expect("build id").len(), 12);
    assert!(!root.join("dist/ui/sw.js").exists());
}

#[test]
fn the_locked_framework_and_binding_versions_are_required() {
    let fixture = fixture();
    let leptos = fixture.path().join("web-dashboard/leptos");
    ui::assert_pins(&leptos).expect("valid lock");
    for version in ["0.9.0-rc1", "0.2.130", "0.4.80", "0.3.107"] {
        write(&leptos, "Cargo.lock", LOCK.replacen(version, "9.8.7", 1));
        let error = ui::assert_pins(&leptos).expect_err("version drift");
        assert!(error.to_string().contains(version), "{error}");
    }
    write(
        &leptos,
        "Cargo.lock",
        format!("{LOCK}[[package]]\nname='wasm-bindgen'\nversion='0.2.130'\n"),
    );
    assert!(
        ui::assert_pins(&leptos).is_err(),
        "only one exact version can be resolved"
    );
}

#[test]
fn release_verifier_rejects_damaged_packaged_files() {
    let fixture = fixture();
    let root = fixture.path();
    let output = root.join("dist/ui");
    let manifest = ui::package_ui(root).expect("package");
    let id = manifest["buildId"].as_str().expect("build id");
    let wasm = manifest["wasm"]["path"].as_str().expect("wasm path");
    let variant = manifest["precompressed"][0]["file"]
        .as_str()
        .expect("variant");
    let retired_wasm = format!("pkg/{id}/ccs_account_dashboard_bg.wasm");
    let versioned_module = format!("pkg/{id}/extra.mjs");
    let page = fs::read_to_string(output.join("app/index.html")).expect("page");
    let page_id = page_identity(&page).expect("page identity");
    let foreign_worker = fs::read_to_string(output.join("sw.js"))
        .expect("worker")
        .replace(page_id, "000000000000");

    for (path, replacement, message) in [
        (variant, Some("corrupt variant"), "precompressed"),
        ("sw.js.gz", Some("unlisted variant"), "precompressed"),
        (
            wasm,
            Some("corrupt wasm"),
            "does not match its build manifest",
        ),
        ("pkg/aac_web_bg.wasm", Some("unversioned"), "unversioned"),
        (
            "extra.wasm",
            Some("second runtime"),
            "only its WebAssembly runtime",
        ),
        (
            "app/index.html",
            Some("<script src='/pkg/000000000000/aac_web.js'></script>"),
            "versioned WebAssembly runtime",
        ),
        ("index.html", Some("<canvas></canvas>"), "retired Slint app"),
        (&retired_wasm, Some("retired wasm"), "retired Slint app"),
        ("sw.js", Some(WORKER), "stamped shell build id"),
        (
            "sw.js",
            Some(&foreign_worker),
            "identity of the packaged page",
        ),
        ("extra.mjs", Some("export {};"), "download the whole app"),
        (
            &versioned_module,
            Some("export {};"),
            "neither installed nor one of the hologram's",
        ),
        (
            "bridge.js",
            Some("export default 0;"),
            "upgrade module byte for byte",
        ),
        ("bridge.js", None, "Missing browser asset"),
        ("app/MartianMono.ttf", None, "Missing browser asset"),
        ("icons/icon.png", None, "Missing browser asset"),
        ("manifest.webmanifest", Some("{}"), "not installable"),
    ] {
        let path = output.join(path);
        let original = fs::read(&path).ok();
        if let Some(replacement) = replacement {
            fs::write(&path, replacement).expect("mutate package");
        } else {
            fs::remove_file(&path).expect("remove package asset");
        }
        let error = bundle::verify(&output).expect_err("invalid package");
        assert!(
            error.to_string().contains(message),
            "{}: {error}",
            path.display()
        );
        if let Some(original) = original {
            fs::write(&path, original).expect("restore package");
            build::mode(&path, 0o644).expect("restore mode");
        } else {
            fs::remove_file(&path).expect("restore package");
        }
    }

    let path = output.join("sw.js");
    let before = fs::read_to_string(&path).expect("worker");
    let missing_bridge = before.replace("\"/bridge.js\",", "");
    assert_ne!(missing_bridge, before);
    fs::write(&path, missing_bridge).expect("incomplete precache");
    let error = bundle::verify(&output).expect_err("incomplete precache");
    assert!(
        error.to_string().contains("download the whole app"),
        "{error}"
    );
    fs::write(&path, before).expect("restore worker");
    bundle::verify(&output).expect("original package");
}

#[cfg(unix)]
#[test]
fn packaging_normalizes_file_and_directory_modes() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = fixture();
    let root = fixture.path();
    build::mode(&root.join("web-dashboard/public/a"), 0o700).expect("fixture folder");
    build::mode(&root.join("web-dashboard/public/a/asset.js"), 0o600).expect("fixture file");

    ui::package_ui(root).expect("package");
    let output = root.join("dist/ui");
    let mode = |path| {
        fs::metadata(output.join(path))
            .expect("asset")
            .permissions()
            .mode()
            & 0o777
    };
    assert_eq!(mode("a"), 0o755);
    assert_eq!(mode("a/asset.js"), 0o644);
    assert_eq!(mode("app"), 0o755);
    assert_eq!(mode("app/index.html"), 0o644);
    bundle::verify(&output).expect("every mode normalized");
    build::mode(&output.join("app/index.html"), 0o600).expect("wrong packaged mode");
    let error = bundle::verify(&output)
        .expect_err("wrong packaged mode")
        .to_string();
    assert!(error.contains("0644"), "{error}");
}

#[test]
fn the_package_records_only_its_own_checkout_commit() {
    use std::process::Command;
    let fixture = fixture();
    let root = fixture.path();
    let git = |args: &[&str]| {
        let result = Command::new("git")
            .current_dir(root)
            .args(args)
            .output()
            .expect("git");
        assert!(result.status.success(), "{args:?}: {result:?}");
        String::from_utf8(result.stdout)
            .expect("git output")
            .trim()
            .to_owned()
    };
    assert!(ui::read_build_commit(root).is_none());
    git(&["init", "-q"]);
    git(&[
        "-c",
        "user.name=Fixture",
        "-c",
        "user.email=fixture@example.invalid",
        "commit",
        "--no-verify",
        "--allow-empty",
        "-qm",
        "fixture",
    ]);
    let commit = git(&["rev-parse", "--short=8", "HEAD"]);
    assert_eq!(ui::read_build_commit(root), Some(commit.clone()));
    assert!(ui::read_build_commit(&root.join("web-dashboard")).is_none());
    assert_eq!(ui::package_ui(root).expect("package")["commit"], commit);
}

#[test]
fn ui_opt_out_and_missing_manifest_stop_before_compilation() {
    use std::process::Command;
    let fixture = fixture();
    let root = fixture.path();
    write(root, "Cargo.toml", "[workspace]\n");
    write(root, "config/tables/providers.json", "[]");
    fs::remove_file(root.join("web-dashboard/leptos/Cargo.toml")).expect("missing manifest");

    for (opt_out, diagnostic) in [
        ("1", "not compiled here"),
        ("0", "Missing the Leptos dashboard crate"),
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_aac-xtask"))
            .args(["build", "ui"])
            .current_dir(root)
            .env("AAC_NO_LOCAL_RUST_BUILD", opt_out)
            .output()
            .expect("xtask");
        assert_eq!(result.status.code(), Some(1));
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(diagnostic),
            "{result:?}"
        );
    }
    assert!(!root.join("dist/ui").exists());
}
