//! The service worker's shell stamp (ported from `web-dashboard/tests/sw-shell-stamp.test.mjs`, which drove the
//! deleted `scripts/build-ui.js`): `build ui` stamps sw.js with a hash of every packaged shell file and the staged
//! frame page, so any shell change installs a new worker (and a new cache), while `pkg/<buildId>/` stays addressed
//! by the wasm hash.
use aac_xtask::ui;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// The wasm id stamped into sw.js before the shell stamp.
const WASM_ID: &str = "586cb2ce4411";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A public folder holding the worker's loader and one module.
fn shell_dir(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("fixture");
    let seed = [
        ("sw.js", "var BUILD_ID = '__AAC_BUILD_ID__';"),
        ("view-model.mjs", "export const a = 1;"),
    ];
    for (name, content) in seed.iter().chain(files) {
        fs::write(dir.path().join(name), content).expect("fixture");
    }
    dir
}

/// The staged frame page names its runtime by the wasm id (`staged_app_files`).
fn app_files(wasm_id: &str, css: &str) -> BTreeMap<String, Vec<u8>> {
    BTreeMap::from([
        (
            "app/index.html".to_string(),
            format!("<link rel=\"modulepreload\" href=\"/pkg/{wasm_id}/aac_web.js\">").into_bytes(),
        ),
        ("app/app.css".to_string(), css.as_bytes().to_vec()),
    ])
}

/// The shell hash and the worker stamped with it.
fn stamp_with_runtime(dir: &Path, wasm_id: &str, css: &str, runtime: &str) -> (String, String) {
    let mut staged = app_files(wasm_id, css);
    staged.insert(ui::SW_RUNTIME.into(), runtime.as_bytes().to_vec());
    let shell = ui::shell_fingerprint(dir, &staged).expect("shell");
    let hash = shell["sha256"].as_str().expect("hash").to_string();
    let source = fs::read_to_string(dir.join("sw.js")).expect("sw.js");
    let sw = ui::stamped_sw(&source, &hash[..12], None).expect("stamp");
    (hash, sw)
}

fn stamp(dir: &Path, wasm_id: &str, css: &str) -> (String, String) {
    stamp_with_runtime(dir, wasm_id, css, "// runtime")
}

#[test]
fn identical_shell_inputs_give_an_identical_stamp() {
    let dir = shell_dir(&[]);
    let a = stamp(dir.path(), WASM_ID, "body{}");
    let b = stamp(dir.path(), WASM_ID, "body{}");
    assert_eq!(a, b);
    assert!(
        a.0[..12]
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    );
}

#[test]
fn the_stamp_is_taken_from_the_real_packaged_shell_and_frame_page_and_is_deterministic() {
    let public = repo().join("web-dashboard/public");
    let mut staged =
        ui::staged_app_files(&repo().join("web-dashboard/leptos"), WASM_ID).expect("app");
    staged.insert(ui::SW_RUNTIME.into(), b"// runtime".to_vec());
    let a = ui::shell_fingerprint(&public, &staged).expect("shell");
    let b = ui::shell_fingerprint(&public, &staged).expect("shell");
    assert_eq!(a, b);
    let expected = ui::list_files(&public)
        .expect("public")
        .iter()
        .filter(|path| path.as_str() != ui::SW_RUNTIME)
        .count()
        + staged.len();
    assert_eq!(a["files"], expected, "the shell hashes every packaged file");
    // The release has 17 public files, four staged app files and the packaged worker runtime.
    assert!(expected >= 22, "{expected} shell files");
    assert_ne!(&a["sha256"].as_str().expect("hash")[..12], WASM_ID);
    // The staged page starts that build's runtime and its stylesheet by content.
    let page = std::str::from_utf8(&staged["app/index.html"]).expect("page");
    assert!(page.contains(&format!("/pkg/{WASM_ID}/aac_web.js")));
    let css = page.find("/app/app.css?v=").expect("stylesheet");
    let version = &page[css + 15..css + 27];
    assert!(
        version
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)),
        "{version}"
    );
    assert!(!page.contains("{{PKG}}") && !page.contains("{{CSS}}"));
}

#[test]
fn changing_any_one_shell_file_alone_rolls_the_service_worker() {
    for (name, file, content) in [
        (
            "sw.js source",
            "sw.js",
            "var BUILD_ID = '__AAC_BUILD_ID__'; // changed",
        ),
        ("a .mjs module", "view-model.mjs", "export const a = 2;"),
        ("a new .mjs file", "extra.mjs", "export const extra = true;"),
    ] {
        let dir = shell_dir(&[]);
        let before = stamp(dir.path(), WASM_ID, "body{}");
        fs::write(dir.path().join(file), content).expect("change");
        let after = stamp(dir.path(), WASM_ID, "body{}");
        assert_ne!(after.0, before.0, "{name} rolls the shell");
        assert_ne!(after.1, before.1, "{name} rolls the worker");
    }
}

#[test]
fn a_packaged_worker_runtime_change_alone_rolls_the_service_worker() {
    let dir = shell_dir(&[]);
    let before = stamp(dir.path(), WASM_ID, "body{}");
    let after = stamp_with_runtime(dir.path(), WASM_ID, "body{}", "// runtime v2");
    assert_ne!(after.0, before.0);
    assert_ne!(after.1, before.1);
}

#[test]
fn a_stylesheet_change_alone_rolls_the_service_worker() {
    let dir = shell_dir(&[]);
    let before = stamp(dir.path(), WASM_ID, "body{}");
    let after = stamp(dir.path(), WASM_ID, "body{color:red}");
    assert_ne!(after.0, before.0);
    assert_ne!(after.1, before.1);
}

#[test]
fn a_wasm_only_change_keeps_pkg_content_addressed_but_still_rolls_the_worker_via_the_frame_page() {
    let dir = shell_dir(&[]);
    let before = stamp(dir.path(), "aaaaaaaaaaaa", "body{}");
    let after = stamp(dir.path(), "bbbbbbbbbbbb", "body{}");
    // The staged frame page embeds the new pkg/ path, so the shell stamp rolls; the pkg/ folder name itself stays
    // the wasm hash, stamped elsewhere in the build.
    assert_ne!(after.0, before.0);
    let page = &app_files("bbbbbbbbbbbb", "body{}")["app/index.html"];
    assert!(String::from_utf8_lossy(page).contains("pkg/bbbbbbbbbbbb/"));
}

#[test]
fn the_new_sw_js_differs_from_the_wasm_stamped_bytes_installed_clients_already_run() {
    let dir = shell_dir(&[]);
    let (hash, sw) = stamp(dir.path(), WASM_ID, "body{}");
    let shell_id = &hash[..12];
    assert_ne!(shell_id, WASM_ID);
    let source = fs::read_to_string(dir.path().join("sw.js")).expect("sw.js");
    let old = ui::stamped_sw(&source, WASM_ID, None).expect("stamp");
    assert_ne!(sw, old, "old worker clients must see a different sw.js");
    // The worker names its cache after the shell id (aac-sw `cache_name` takes 12 lowercase hex digits), so the
    // cache rolls with it.
    assert!(
        shell_id.len() == 12
            && shell_id
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)),
        "{shell_id}"
    );
    // The worker carries exactly the shell id, no placeholder left.
    assert_eq!(sw.matches(&format!("'{shell_id}'")).count(), 1);
    assert!(!sw.contains("__AAC_BUILD_ID__"));
}

/// The repository's sw.js is the loader the runtime expects: the two placeholders exactly once each, then the
/// runtime, its module and the start call.
#[test]
fn the_shipped_sw_js_only_loads_the_rust_worker() {
    let source = fs::read_to_string(repo().join("web-dashboard/public/sw.js")).expect("sw.js");
    let stamped = ui::stamped_sw(&source, "0123456789ab", Some(&["/".to_string()])).expect("stamp");
    assert!(stamped.contains("var BUILD_ID = '0123456789ab';"));
    assert!(stamped.contains("var PRECACHE = [\"/\"];"));
    let code: Vec<&str> = source
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("//"))
        .collect();
    assert_eq!(
        code,
        [
            "var BUILD_ID = '__AAC_BUILD_ID__';",
            "var PRECACHE = [/*__AAC_PRECACHE__*/];",
            &format!("importScripts('./{}');", ui::SW_RUNTIME),
            &format!(
                "wasm_bindgen.initSync({{ module: {}() }});",
                ui::SW_MODULE_FN
            ),
            "wasm_bindgen.start(BUILD_ID, PRECACHE);",
        ]
    );
}
