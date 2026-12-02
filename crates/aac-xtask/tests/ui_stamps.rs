//! The native stamps of `aac-xtask ui-validate` (reference: the deleted `scripts/validate-ui.js` and
//! the eight cases in `tests/unit/scripts/build-ui.test.ts` that drove it). Each test builds a
//! minimal packaged dashboard, then breaks one stamp and reads the refusal.
use aac_xtask::ui;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

const ID: &str = "0123456789ab";

/// A checkout shaped like the ones `build ui` packages: the Leptos crate, the public files, and a
/// `dist/ui` manifest whose source and shell stamps are current.
fn fixture() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().expect("fixture");
    let root = tmp.path().to_path_buf();
    let leptos = root.join("web-dashboard/leptos");
    for dir in ["style", "fonts"] {
        fs::create_dir_all(leptos.join(dir)).expect("dirs");
    }
    fs::create_dir_all(root.join("web-dashboard/public")).expect("public");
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
    let mut staged = ui::staged_app_files(&root.join("web-dashboard/leptos"), ID).expect("app");
    let runtime = b"// packaged runtime";
    staged.insert(ui::SW_RUNTIME.into(), runtime.to_vec());
    let shell = ui::shell_fingerprint(&root.join("web-dashboard/public"), &staged).expect("shell");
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
    fs::write(root.join("dist/ui").join(ui::SW_RUNTIME), runtime).expect("worker runtime");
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
fn refuses_a_workspace_lock_change_after_the_build() {
    let (_tmp, root) = fixture();
    let workspace_lock = root.join("Cargo.lock");
    let lock = "version = 4\n\n[[package]]\nname = \"pin-project-lite\"\nversion = \"0.2.17\"\n";
    fs::write(&workspace_lock, lock).expect("workspace lock");
    package(&root);
    ui::validate_stamps(&root).expect("built with these dependencies");
    fs::write(&workspace_lock, lock.replace("0.2.17", "0.2.18")).expect("workspace lock change");
    assert_refused(&root, "source changed");
}

#[test]
fn refuses_a_worker_source_change_with_an_unchanged_packaged_runtime() {
    let (_tmp, root) = fixture();
    let policy = root.join("crates/aac-sw/src/policy.rs");
    fs::create_dir_all(policy.parent().expect("directory")).expect("worker source");
    fs::write(&policy, "// original policy").expect("worker policy");
    package(&root);
    ui::validate_stamps(&root).expect("built with this policy");
    fs::write(&policy, "// changed policy").expect("worker policy edit");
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

#[cfg(unix)]
#[test]
fn refuses_linked_public_inputs() {
    use std::os::unix::fs::symlink;
    let (_tmp, root) = fixture();
    package(&root);
    let public = root.join("web-dashboard/public");
    let computers = public.join("computers.json");
    symlink(public.join("sw.js"), &computers).expect("linked computer registry");
    assert_refused(&root, "symlinks");
    fs::remove_file(computers).expect("unlink registry");

    let real = root.join("web-dashboard/moved-public");
    fs::rename(&public, &real).expect("move public inputs");
    symlink(&real, &public).expect("linked public directory");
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

const WASM_ID: &str = "586cb2ce4411";
const SW_SOURCE: &str = "var BUILD_ID = '__AAC_BUILD_ID__';";

fn shell_fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("shell fixture");
    for (file, content) in [
        ("sw.js", SW_SOURCE),
        ("sw-route.js", "// routing"),
        ("view-model.mjs", "export const a = 1;"),
    ] {
        fs::write(dir.path().join(file), content).expect("shell file");
    }
    dir
}

fn shell_stamp(public: &std::path::Path, wasm_id: &str, css: &str) -> (Value, String) {
    let app = std::collections::BTreeMap::from([
        (
            "app/index.html".into(),
            format!("<link rel='modulepreload' href='/pkg/{wasm_id}/aac_web.js'>").into_bytes(),
        ),
        ("app/app.css".into(), css.as_bytes().to_vec()),
    ]);
    let fingerprint = ui::shell_fingerprint(public, &app).expect("shell fingerprint");
    let hash = fingerprint["sha256"].as_str().expect("shell hash");
    let source = fs::read_to_string(public.join("sw.js")).expect("worker source");
    let worker = ui::stamped_sw(&source, &hash[..12], None).expect("stamped worker");
    (fingerprint, worker)
}

#[test]
fn identical_shell_inputs_produce_identical_worker_bytes() {
    let shell = shell_fixture();
    let first = shell_stamp(shell.path(), WASM_ID, "body{}");
    assert_eq!(first, shell_stamp(shell.path(), WASM_ID, "body{}"));
    // Recorded with the legacy build-ui shellFingerprint and stampedSwSource at 05f967a77.
    assert_eq!(
        first.0,
        json!({
            "sha256":"cc0b7b5570860c56a5b49ffe7ad72513a11872d07b456ab82742cad4ab0d3d28",
            "files":5
        })
    );
    assert_eq!(first.1, "var BUILD_ID = 'cc0b7b557086';");
    let id = &first.0["sha256"].as_str().expect("shell hash")[..12];
    assert!(id.bytes().all(|digit| digit.is_ascii_hexdigit()));
}

#[test]
fn hashes_the_real_packaged_shell_and_staged_frame() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let public = root.join("web-dashboard/public");
    let mut staged =
        ui::staged_app_files(&root.join("web-dashboard/leptos"), WASM_ID).expect("frame");
    staged.insert(ui::SW_RUNTIME.into(), b"// packaged runtime".to_vec());
    let first = ui::shell_fingerprint(&public, &staged).expect("fingerprint");
    assert_eq!(
        first,
        ui::shell_fingerprint(&public, &staged).expect("repeat")
    );
    let hashed = first["files"].as_u64().expect("count");
    // The floor covers 17 public assets, four staged app files and the packaged worker.
    assert!(
        hashed >= 22,
        "expected the whole shell, hashed {hashed} files"
    );
    assert_eq!(
        hashed as usize,
        ui::list_files(&public)
            .expect("public files")
            .iter()
            .filter(|path| path.as_str() != ui::SW_RUNTIME)
            .count()
            + staged.len()
    );
    assert_ne!(
        &first["sha256"].as_str().expect("shell hash")[..12],
        WASM_ID
    );
    let page = std::str::from_utf8(&staged["app/index.html"]).expect("page");
    assert!(page.contains(&format!("/pkg/{WASM_ID}/aac_web.js")));
    let css_id = aac_xtask::build::sha(&staged["app/app.css"]);
    assert!(page.contains(&format!("/app/app.css?v={}", &css_id[..12])));
    assert!(!page.contains("{{PKG}}") && !page.contains("{{CSS}}"));
}

#[test]
fn changing_the_worker_source_alone_rolls_the_shell_stamp() {
    assert_shell_file_rolls_stamp("sw.js", "var BUILD_ID = '__AAC_BUILD_ID__'; // changed");
}

#[test]
fn changing_the_routing_policy_alone_rolls_the_shell_stamp() {
    assert_shell_file_rolls_stamp("sw-route.js", "// routing v2");
}

#[test]
fn changing_a_module_alone_rolls_the_shell_stamp() {
    assert_shell_file_rolls_stamp("view-model.mjs", "export const a = 2;");
}

#[test]
fn adding_a_module_alone_rolls_the_shell_stamp() {
    assert_shell_file_rolls_stamp("extra.mjs", "export const extra = true;");
}

fn assert_shell_file_rolls_stamp(file: &str, new_content: &str) {
    let shell = shell_fixture();
    let before = shell_stamp(shell.path(), WASM_ID, "body{}");
    fs::write(shell.path().join(file), new_content).expect("change shell file");
    let after = shell_stamp(shell.path(), WASM_ID, "body{}");
    assert_ne!(after.0["sha256"], before.0["sha256"]);
    assert_ne!(after.1, before.1);
}

#[test]
fn changing_the_stylesheet_alone_rolls_the_shell_stamp() {
    let shell = shell_fixture();
    let before = shell_stamp(shell.path(), WASM_ID, "body{}");
    let after = shell_stamp(shell.path(), WASM_ID, "body{color:red}");
    assert_ne!(after.0["sha256"], before.0["sha256"]);
    assert_ne!(after.1, before.1);
}

#[test]
fn changing_the_wasm_id_rolls_the_shell_stamp_via_the_frame() {
    let shell = shell_fixture();
    let before = shell_stamp(shell.path(), "aaaaaaaaaaaa", "body{}");
    let after = shell_stamp(shell.path(), "bbbbbbbbbbbb", "body{}");
    assert_ne!(after.0["sha256"], before.0["sha256"]);
    assert_ne!(after.1, before.1);
}

#[test]
fn the_shell_worker_replaces_previously_wasm_stamped_worker_bytes() {
    let shell = shell_fixture();
    let (fingerprint, worker) = shell_stamp(shell.path(), WASM_ID, "body{}");
    let shell_id = &fingerprint["sha256"].as_str().expect("shell hash")[..12];
    let old_worker = ui::stamped_sw(SW_SOURCE, WASM_ID, None).expect("old worker");
    assert_ne!(shell_id, WASM_ID);
    assert_ne!(worker, old_worker);
    assert_eq!(worker.matches(&format!("'{shell_id}'")).count(), 1);
    assert!(!worker.contains("__AAC_BUILD_ID__"));
}
