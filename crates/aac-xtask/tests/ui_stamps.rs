//! The native stamps of `aac-xtask ui-validate` (reference: the deleted `scripts/validate-ui.js` and
//! the eight cases in `tests/unit/scripts/build-ui.test.ts` that drove it). Each test builds a
//! minimal packaged dashboard, then breaks one stamp and reads the refusal.
use aac_xtask::ui;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

const ID: &str = "0123456789ab";

/// A checkout shaped like the ones `build ui` packages: the Leptos crate, the public files with the
/// generated service-worker policy, and a `dist/ui` manifest whose source and shell stamps are current.
fn fixture() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().expect("fixture");
    let root = tmp.path().to_path_buf();
    let leptos = root.join("web-dashboard/leptos");
    for dir in ["style", "fonts"] {
        fs::create_dir_all(leptos.join(dir)).expect("dirs");
    }
    fs::create_dir_all(root.join("web-dashboard/public")).expect("public");
    aac_xtask::sw_route::write(&root).expect("generated routing policy");
    fs::write(
        leptos.join("index.html"),
        "<link href='{{CSS}}'><script src='{{PKG}}/aac_web.js'></script><p>{{PKG}}/aac_web_bg.wasm</p>",
    )
    .expect("html");
    fs::write(
        leptos.join("style/app.css"),
        "body{color:red;}\n".repeat(20),
    )
    .expect("css");
    for font in ["MartianMono.ttf", "OFL-MartianMono.txt"] {
        fs::write(leptos.join("fonts").join(font), font).expect("font");
    }
    fs::write(
        root.join("web-dashboard/public/view-model.mjs"),
        "export const view = 1;\n",
    )
    .expect("shell file");
    (tmp, root)
}

/// Package the fixture and return the manifest the validator must accept.
fn package(root: &Path) -> Value {
    let source = ui::leptos_fingerprint(root).expect("source stamp");
    let app = ui::staged_app_files(&root.join("web-dashboard/leptos"), ID).expect("app");
    let shell = ui::shell_fingerprint(&root.join("web-dashboard/public"), &app).expect("shell");
    let hash = shell["sha256"].as_str().expect("shell hash").to_string();
    let manifest = json!({
        "schemaVersion": 2,
        "framework": "leptos",
        "version": ui::LEPTOS_VERSION,
        "target": "wasm32-unknown-unknown",
        "entry": "app/index.html",
        "source": source,
        "buildId": ID,
        "shellBuildId": &hash[..12],
        "shell": shell,
    });
    fs::create_dir_all(root.join("dist/ui")).expect("dist");
    fs::write(
        root.join("dist/ui/ui-build-manifest.json"),
        serde_json::to_vec_pretty(&manifest).expect("json"),
    )
    .expect("manifest");
    manifest
}

fn refusal(root: &Path) -> String {
    ui::validate_stamps(root)
        .expect_err("the stamp must be refused")
        .to_string()
}

fn assert_refused(root: &Path, expected: &str) {
    let error = refusal(root);
    assert!(
        error.contains(expected),
        "expected {expected:?} in {error:?}"
    );
}

#[test]
fn asks_for_a_build_when_dist_ui_was_never_built() {
    let (_tmp, root) = fixture();
    let error = refusal(&root);
    assert!(error.contains("not built"), "{error}");
    assert!(error.contains("build ui"), "{error}");
}

#[test]
fn refuses_a_source_change_after_the_build() {
    let (_tmp, root) = fixture();
    package(&root);
    ui::validate_stamps(&root).expect("built from these sources");
    fs::write(
        root.join("web-dashboard/leptos/style/app.css"),
        "p{color:red}\n",
    )
    .expect("edit");
    assert_refused(&root, "source changed");
}

#[test]
fn refuses_a_changed_shared_computer_registry_after_the_build() {
    let (_tmp, root) = fixture();
    let registry = root.join("web-dashboard/public/computers.json");
    fs::write(&registry, "{}").expect("registry");
    package(&root);
    ui::validate_stamps(&root).expect("built from these sources");
    fs::write(&registry, r#"{"future":{}}"#).expect("registry change");
    assert_refused(&root, "source changed");
}

#[test]
fn invalidates_the_package_when_the_wasm_compiler_features_change() {
    let (_tmp, root) = fixture();
    let config = root.join("web-dashboard/leptos/.cargo/config.toml");
    fs::create_dir_all(config.parent().expect("dir")).expect("dirs");
    fs::write(&config, "[target.wasm32-unknown-unknown]\nrustflags = []\n").expect("config");
    package(&root);
    ui::validate_stamps(&root).expect("built with these features");
    fs::write(
        &config,
        "[target.wasm32-unknown-unknown]\nrustflags = [\"-C\", \"target-feature=+simd128\"]\n",
    )
    .expect("config change");
    assert_refused(&root, "source changed");
}

#[test]
fn invalidates_the_package_when_the_toolchain_changes() {
    let (_tmp, root) = fixture();
    let toolchain = root.join("web-dashboard/leptos/rust-toolchain.toml");
    fs::write(&toolchain, "[toolchain]\nchannel = \"1.99.1\"\n").expect("toolchain");
    package(&root);
    ui::validate_stamps(&root).expect("built with this toolchain");
    fs::write(&toolchain, "[toolchain]\nchannel = \"1.99.2\"\n").expect("toolchain change");
    assert_refused(&root, "source changed");
}

#[test]
fn refuses_a_missing_crate_instead_of_reading_a_stale_stamp() {
    let (_tmp, root) = fixture();
    package(&root);
    fs::rename(
        root.join("web-dashboard/leptos"),
        root.join("web-dashboard/moved"),
    )
    .expect("move");
    assert_refused(&root, "build root is missing");
}

#[cfg(unix)]
#[test]
fn refuses_a_linked_crate_or_a_dangling_link_among_the_inputs() {
    use std::os::unix::fs::symlink;
    let (_tmp, root) = fixture();
    package(&root);
    let leptos = root.join("web-dashboard/leptos");
    fs::rename(&leptos, root.join("web-dashboard/real")).expect("rename");
    symlink(root.join("web-dashboard/real"), &leptos).expect("link");
    assert_refused(&root, "real folder");
    fs::remove_file(&leptos).expect("unlink");
    fs::rename(root.join("web-dashboard/real"), &leptos).expect("restore");
    fs::create_dir_all(leptos.join("src")).expect("src");
    symlink(root.join("nowhere.rs"), leptos.join("src/gone.rs")).expect("dangling");
    assert_refused(&root, "symlinks");
}

#[test]
fn validates_current_inputs_without_rewriting_the_package() {
    let (_tmp, root) = fixture();
    let manifest = package(&root);
    let path = root.join("dist/ui/ui-build-manifest.json");
    let before = fs::read(&path).expect("manifest");
    let source = ui::validate_stamps(&root).expect("current");
    assert_eq!(source, manifest["source"]);
    assert!(
        source["files"].as_u64().expect("file count") > 0,
        "{source}"
    );
    assert_eq!(fs::read(&path).expect("manifest"), before);
}

#[test]
fn rejects_a_stale_shell_after_a_public_file_changes_even_when_the_wasm_is_valid() {
    let (_tmp, root) = fixture();
    package(&root);
    ui::validate_stamps(&root).expect("built from this shell");
    fs::write(
        root.join("web-dashboard/public/view-model.mjs"),
        "export const view = 2;\n",
    )
    .expect("edit");
    assert_refused(&root, "shell changed");
}
