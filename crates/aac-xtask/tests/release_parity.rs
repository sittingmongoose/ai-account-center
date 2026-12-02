//! Offline release and guard parity against the retained script oracles.
use aac_xtask::{build::sha, bundle, guards, lineage};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::Command,
};
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("fixture")
}
fn scratch() -> PathBuf {
    tempfile::Builder::new()
        .prefix("aac-x2-")
        .tempdir()
        .expect("fixture")
        .keep()
}
fn node(code: &str, args: &[&str]) -> Value {
    let o = Command::new("node")
        .current_dir(root())
        .arg("-e")
        .arg(code)
        .args(args)
        .output()
        .expect("fixture");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).expect("fixture")
}
/// Run a Node module and parse the JSON it prints.
fn node_module(code: &str) -> Value {
    let o = Command::new("node")
        .current_dir(root())
        .args(["--input-type=module", "-e", code])
        .output()
        .expect("fixture");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).expect("fixture")
}
#[test]
fn lineage_parser_normalizes_and_refuses() {
    let a = "a".repeat(40);
    let b = "b".repeat(40);
    assert_eq!(lineage::parse_build(&Value::Null), None);
    assert_eq!(
        lineage::parse_build(&json!({"version":1,"commit":null})),
        Some(json!({"commit":null,"branch":null,"dirty":null,"onMain":null,"lineage":[]}))
    );
    assert_eq!(
        lineage::parse_build(
            &json!({"version":1,"commit":a,"dirty":false,"onMain":true,"branch":"topic/x","lineage":[a.clone()]})
        ),
        Some(
            json!({"commit":a,"branch":"topic/x","dirty":false,"onMain":true,"shallow":false,"lineage":[a.clone()]})
        )
    );
    // A record whose first commit is not its HEAD proves nothing.
    assert_eq!(
        lineage::parse_build(&json!({"version":1,"commit":a,"dirty":false,"lineage":[b]})),
        None
    );
    // A branch name that is not an identifier is dropped, not echoed.
    assert_eq!(
        lineage::parse_build(&json!({"version":1,"commit":a,"dirty":false,"onMain":true,"branch":"bad branch","lineage":[a.clone()]})).expect("parse")["branch"],
        Value::Null
    );
}
#[test]
fn lineage_problem_explains_dirty_and_unmerged_builds() {
    let a = "a".repeat(40);
    let build = |dirty: bool, main: bool| json!({"commit":a,"branch":"topic/x","dirty":dirty,"onMain":main,"lineage":[a.clone()]});
    assert_eq!(lineage::build_problem(&build(false, true)), None);
    assert_eq!(
        lineage::build_problem(&build(true, true)).expect("problem"),
        format!(
            "This package was built from {} (topic/x) with uncommitted changes. A later build could not keep them. Commit, merge into main and rebuild.",
            &a[..8]
        )
    );
    assert_eq!(
        lineage::build_problem(&build(false, false)).expect("problem"),
        format!(
            "This package was built from {} (topic/x), which is not on origin/main. A fix installed before it is merged is removed by the next build of main. Merge it into main, push, then rebuild and install.",
            &a[..8]
        )
    );
}
#[test]
fn deploy_refusal_and_override() {
    let dir = scratch();
    let ccs = dir.join("ccs");
    fs::create_dir_all(dir.join("dist")).expect("fixture");
    fs::create_dir(&ccs).expect("fixture");
    let a = "a".repeat(40);
    let b = "b".repeat(40);
    let install =
        " Only for an intentional rollback or emergency, set AAC_ALLOW_DEPLOY_REGRESSION=1.";
    for missing in [false, true] {
        for dirty in [false, true] {
            let v = json!({"version":1,"commit":a,"branch":"main","dirty":false,"onMain":true,"lineage":if missing{vec![a.clone()]}else{vec![a.clone(),b.clone()]}});
            fs::write(dir.join("dist/build-info.json"), v.to_string()).expect("fixture");
            fs::write(
                ccs.join("deployed-build.json"),
                json!({"version":1,"commit":b,"branch":"fix/retained","dirty":dirty}).to_string(),
            )
            .expect("fixture");
            let running = format!("{} (fix/retained)", &b[..8]);
            // A dirty running build is refused before the package's own commits are compared.
            let problem = if dirty {
                Some(format!(
                    "The dashboard on this computer runs {running} with uncommitted changes, which this package cannot prove it keeps."
                ))
            } else if missing {
                Some(format!(
                    "This package ({} (main)) does not contain {running}, which the dashboard on this computer runs. Installing it would remove deployed fixes. Merge fix/retained into main, rebuild from main and install that package.",
                    &a[..8]
                ))
            } else {
                None
            };
            for override_allowed in [false, true] {
                let expected = match &problem {
                    None => json!({"ok":true,"message":null}),
                    Some(p) if override_allowed => {
                        json!({"ok":true,"message":format!("{p} Installing anyway because AAC_ALLOW_DEPLOY_REGRESSION=1.")})
                    }
                    Some(p) => json!({"ok":false,"message":format!("{p}{install}")}),
                };
                assert_eq!(lineage::check(&dir, &ccs, override_allowed), expected);
            }
        }
    }
}

#[test]
fn lineage_check_refuses_an_excluded_ledger_through_dot_segments() {
    let dir = tempfile::tempdir().expect("fixture checkout");
    let root = dir.path();
    fs::write(root.join("Cargo.toml"), "[workspace]\n").expect("workspace");
    fs::create_dir_all(root.join("config/tables")).expect("tables");
    fs::write(root.join("config/tables/providers.json"), "{}").expect("providers");
    fs::create_dir(root.join("dist")).expect("dist");
    let package = "a".repeat(40);
    let deployed = "b".repeat(40);
    fs::write(
        root.join("dist/build-info.json"),
        json!({"version":1,"commit":package,"branch":"main","dirty":false,"onMain":true,"lineage":[package]}).to_string(),
    )
    .expect("build metadata");
    for storage in ["storage", "storage/.ccs"] {
        fs::create_dir_all(root.join(storage)).expect("storage");
        fs::write(
            root.join(storage).join("deployed-build.json"),
            json!({"version":1,"commit":deployed,"branch":"fix/retained","dirty":false})
                .to_string(),
        )
        .expect("deployment ledger");
    }

    let results = [
        ("CCS_DIR", root.join("missing/../storage")),
        ("CCS_HOME", PathBuf::from("missing/../storage")),
    ]
    .map(|(key, path)| {
        Command::new(env!("CARGO_BIN_EXE_aac-xtask"))
            .args(["release", "lineage", "check"])
            .current_dir(root)
            .env_remove("CCS_DIR")
            .env("CCS_HOME", root)
            .env_remove("AAC_ALLOW_DEPLOY_REGRESSION")
            .env(key, path)
            .output()
            .expect("lineage check")
    });
    assert_eq!(
        results.each_ref().map(|output| output.status.code()),
        [Some(1), Some(1)]
    );
    for output in results {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("does not contain bbbbbbbb (fix/retained)"),
            "{stderr}"
        );
    }
}

#[test]
fn private_directory_preserves_existing() {
    let dir = scratch();
    let p = dir.join("storage");
    lineage::initialize(&p).expect("fixture");
    fs::write(p.join("keep"), "existing").expect("fixture");
    lineage::initialize(&p).expect("fixture");
    assert_eq!(
        fs::read_to_string(p.join("keep")).expect("fixture"),
        "existing"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt, symlink};
        assert_eq!(
            fs::metadata(&p).expect("fixture").permissions().mode() & 0o777,
            0o700
        );
        let bad = dir.join("dangling");
        symlink(dir.join("absent"), &bad).expect("fixture");
        assert!(lineage::initialize(&bad).is_err());
        assert!(fs::symlink_metadata(bad).expect("fixture").is_symlink());
    }
}
#[test]
fn personal_scanner_finds_words_and_both_address_forms() {
    let text =
        "workMac2 workMac2\n192.168.10.20 ::ffff:c0a8:0a14\nabc192.168.10.20 1.192.168.10.20\n";
    let words: BTreeSet<_> = ["workmac2", "work", "mac", "2"]
        .map(|s| sha(s.as_bytes()))
        .into_iter()
        .collect();
    let prefix = sha(b"192.168.10");
    let ips: BTreeSet<_> = [prefix.clone()].into_iter().collect();
    let expected = json!([
        {"line":1,"hash":sha(b"workmac2"),"kind":"word"},
        // One hit per unique word per line; the identifier splits into work, mac and 2.
        {"line":1,"hash":sha(b"work"),"kind":"word"},
        {"line":1,"hash":sha(b"mac"),"kind":"word"},
        {"line":1,"hash":sha(b"2"),"kind":"word"},
        // Dotted and IPv4-mapped hex forms are both read; a prefix inside another address is not.
        {"line":2,"hash":prefix,"kind":"ipv4"},
        {"line":2,"hash":prefix,"kind":"ipv4"},
        {"line":3,"hash":sha(b"192.168.10"),"kind":"ipv4"}
    ]);
    let js = node(
        "const guard = require('./scripts/personal-detail-guard.js');
         const [text, words, ipv4] = process.argv.slice(1);
         console.log(JSON.stringify(guard.scanText(text, {
           words: new Set(JSON.parse(words)), ipv4: new Set(JSON.parse(ipv4))
         })));",
        &[text, &json!(words).to_string(), &json!(ips).to_string()],
    );
    assert_eq!(js, expected);
    assert_eq!(json!(guards::scan_text(text, &words, &ips)), expected);
}

#[test]
fn personal_guard_policy_matches_the_pre_push_guard() {
    let rust: Value =
        serde_json::from_str(include_str!("../src/guard-policy.json")).expect("guard policy");
    let js = node(
        "const {blockedWords, blockedIpv4Prefixes, allowed} =
           require('./scripts/personal-detail-guard.js');
         console.log(JSON.stringify({
           words: [...blockedWords].sort(), ipv4: [...blockedIpv4Prefixes].sort(), allowed
         }));",
        &[],
    );
    for (key, minimum) in [("words", 5), ("ipv4", 1)] {
        let hashes: BTreeSet<String> =
            serde_json::from_value(rust[key].clone()).expect("blocked hashes");
        assert!(hashes.len() >= minimum, "blocked {key}");
        assert_eq!(json!(hashes), js[key], "blocked {key}");
    }
    assert_eq!(rust["allowed"], js["allowed"], "path and count allowlist");
    let allowed = rust["allowed"].as_object().expect("allowlist");
    assert!(!allowed.is_empty());
    for (file, allowances) in allowed {
        for hash in allowances.as_object().expect("file allowlist").keys() {
            let hash = json!(hash);
            assert!(
                ["words", "ipv4"].into_iter().any(|key| {
                    rust[key]
                        .as_array()
                        .expect("blocked hashes")
                        .contains(&hash)
                }),
                "{file} has an allowance for an unblocked hash"
            );
        }
    }
}

#[test]
fn personal_guard_refuses_a_blocked_line_in_the_retired_bridge() {
    let dir = tempfile::tempdir().expect("fixture checkout");
    let fixture = dir.path().to_str().expect("fixture path");
    let bridge = "scripts/claude-history/history_index_node_bridge_v2.cjs";
    let js = node(
        r"const fs = require('node:fs');
         const path = require('node:path');
         const {execFileSync} = require('node:child_process');
         const {scanText, scanRepository} = require('./scripts/personal-detail-guard.js');
         const [root, bridge] = process.argv.slice(1);
         const history = fs.readFileSync('crates/aac-agent/src/history.rs', 'utf8');
         const hit = scanText(history).find(({kind}) => kind === 'word');
         if (!hit) throw new Error('The allowlisted fixture has no blocked word');
         const planted = path.join(root, bridge);
         fs.mkdirSync(path.dirname(planted), {recursive: true});
         fs.writeFileSync(planted, history.split('\n')[hit.line - 1] + '\n');
         execFileSync('git', ['init', '-q'], {cwd: root});
         execFileSync('git', ['add', '--', bridge], {cwd: root});
         console.log(JSON.stringify(scanRepository(root)));",
        &[fixture, bridge],
    );
    assert_eq!(
        js,
        json!([{"file":bridge,"kind":"word","lines":[1],"count":1}])
    );
    assert_eq!(json!(guards::personal(dir.path()).expect("Rust guard")), js);
}
#[test]
fn inventory_matches_node_bytes() {
    let dir = scratch();
    fs::create_dir_all(dir.join("tests/spec")).expect("fixture");
    fs::write(dir.join("package.json"), "{}").expect("fixture");
    for name in ["a.test.js", "auth.spec.ts", "suite.rs", "helper_test.py"] {
        fs::write(dir.join(name), "#[test]\nfetch('/x'); testCases\n").expect("fixture");
    }
    let o = Command::new("git")
        .arg("init")
        .arg(&dir)
        .output()
        .expect("fixture");
    assert!(o.status.success());
    let o = Command::new("git")
        .arg("-C")
        .arg(&dir)
        .args(["add", "."])
        .output()
        .expect("fixture");
    assert!(o.status.success());
    fs::write(
        dir.join("tests/spec/inventory.mjs"),
        fs::read(root().join("tests/spec/inventory.mjs")).expect("fixture"),
    )
    .expect("fixture");
    let o = Command::new("node")
        .arg(dir.join("tests/spec/inventory.mjs"))
        .arg("--regenerate")
        .output()
        .expect("fixture");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let (actual, _) = guards::inventory(&dir).expect("fixture");
    assert_eq!(
        actual,
        fs::read_to_string(dir.join("tests/spec/test-inventory.json")).expect("fixture")
    );
}
#[test]
fn bundle_rejects_manifest_and_traversal() {
    let dir = scratch();
    fs::write(dir.join("ui-build-manifest.json"), "{}").expect("fixture");
    let err = bundle::verify(&dir)
        .expect_err("invalid bundle must be rejected")
        .to_string();
    assert_eq!(
        err,
        "The packaged dashboard manifest is schemaVersion null, not 3. Rebuild the dashboard."
    );
    fs::write(
        dir.join("ui-build-manifest.json"),
        json!({"schemaVersion":2,"framework":"leptos"}).to_string(),
    )
    .expect("fixture");
    assert_eq!(
        bundle::verify(&dir)
            .expect_err("a manifest without the packaged file table is refused")
            .to_string(),
        "The packaged dashboard manifest is schemaVersion 2, not 3. Rebuild the dashboard."
    );
    fs::write(
        dir.join("ui-build-manifest.json"),
        json!({"schemaVersion":3}).to_string(),
    )
    .expect("fixture");
    assert_eq!(
        bundle::verify(&dir)
            .expect_err("invalid bundle must be rejected")
            .to_string(),
        "The packaged dashboard must be Leptos 0.9.0-rc1 for WebAssembly."
    );
    for bad in [
        "../x", "/x", "x//y", "x/./y", "x\\y", "", "x/../y", "..", ".", "/", "x//", "../", "x/./",
        "x/..", "\\\\x",
    ] {
        assert!(!bundle::safe_path(bad), "{bad:?}");
    }
    // Round 2: a platform root never names a packaged file, on this platform or another.
    for bad in [
        "C:/x/",
        "C:x",
        "C:",
        "c:/x/",
        "C:\\x",
        "\\\\server\\x",
        "//server/x",
    ] {
        assert!(!bundle::safe_path(bad), "{bad:?}");
    }
}
#[test]
fn bundle_accepts_the_manifest_directory_entries() {
    for good in [
        "package.json",
        "dist/",
        "dist/ui/",
        "scripts/",
        "crates/aac-core/",
        "config/tables/",
        "web-dashboard/public/",
    ] {
        assert!(bundle::safe_path(good), "{good:?}");
    }
    let manifest: Value =
        serde_json::from_slice(&fs::read(root().join("package.json")).expect("fixture"))
            .expect("fixture");
    let files = manifest["files"].as_array().expect("fixture");
    assert!(!files.is_empty());
    for item in files {
        let item = item.as_str().expect("fixture");
        assert!(bundle::safe_path(item), "{item:?}");
    }
    assert!(
        files
            .iter()
            .any(|item| item.as_str().is_some_and(|s| s.ends_with('/'))),
        "the packaged manifest must keep listing folders with a trailing slash"
    );
}
/// Set 0755 on every folder and 0644 on every file below `dir`, as the packaged dashboard ships.
fn modes(dir: &Path) {
    aac_xtask::build::mode(dir, 0o755).expect("fixture");
    for e in fs::read_dir(dir).expect("fixture") {
        let p = e.expect("fixture").path();
        if p.is_dir() {
            modes(&p);
        } else {
            aac_xtask::build::mode(&p, 0o644).expect("fixture");
        }
    }
}
/// A complete packaged dashboard the release verifier accepts, written under `dir`.
fn ui_fixture(dir: &Path, id: &str, shell: &str) -> Value {
    let assets=[("bridge.js",fs::read(root().join("web-dashboard/public/bridge.js")).expect("fixture")),("app/index.html",format!("<html>/pkg/{id}/aac_web.js /pkg/{id}/aac_web_bg.wasm</html>").into_bytes()),("app/app.css",b"body{}".to_vec()),("app/MartianMono.ttf",b"font".to_vec()),("app/OFL-MartianMono.txt",b"license".to_vec()),("sw-route.js",b"route".to_vec()),("status-bar.css",b"body{}".to_vec()),("icon.png",b"png".to_vec()),("manifest.webmanifest",json!({"name":"AI Account Center","short_name":"AAC","start_url":"/","display":"standalone","icons":[{"src":"/icon.png","sizes":"192x192"}]}).to_string().into_bytes())];
    for (f, b) in assets {
        let p = dir.join(f);
        fs::create_dir_all(p.parent().expect("fixture")).expect("fixture");
        fs::write(p, b).expect("fixture");
    }
    let pkg = dir.join(format!("pkg/{id}"));
    fs::create_dir_all(&pkg).expect("fixture");
    fs::write(pkg.join("aac_web.js"), "runtime").expect("fixture");
    fs::write(pkg.join("aac_web_bg.wasm"), [0, 97, 115, 109, 1, 0, 0, 0]).expect("fixture");
    // The stamped worker first: the file table below names every packaged original's final bytes.
    let list =
        aac_xtask::ui::precache_list(&aac_xtask::ui::list_files(dir).expect("fixture"), b"body{}");
    fs::write(
        dir.join("sw.js"),
        format!(
            "var BUILD_ID = '{shell}';\nvar PRECACHE = {};",
            serde_json::to_string(&list).expect("fixture")
        ),
    )
    .expect("fixture");
    let files = aac_xtask::ui::packaged_files(dir).expect("fixture");
    let m = json!({"schemaVersion":3,"framework":"leptos","version":"0.9.0-rc1","target":"wasm32-unknown-unknown","entry":"app/index.html","source":{"sha256":"a".repeat(64),"files":1},"buildId":id,"shellBuildId":shell,"shell":{"sha256":format!("{shell}{}","a".repeat(52)),"files":1},"wasm":{"path":format!("pkg/{id}/aac_web_bg.wasm"),"bytes":8,"sha256":sha(&[0,97,115,109,1,0,0,0])},"files":files,"precompressed":[]});
    fs::write(dir.join("ui-build-manifest.json"), m.to_string()).expect("fixture");
    modes(dir);
    m
}

/// The checkout side of a staged dashboard: the Leptos crate's rendered inputs, the shell's own
/// files and one shared source the source stamp covers.
fn ui_source_fixture(checkout: &Path) {
    let leptos = checkout.join("web-dashboard/leptos");
    let public = checkout.join("web-dashboard/public");
    fs::create_dir_all(leptos.join("style")).expect("fixture");
    fs::create_dir_all(leptos.join("fonts")).expect("fixture");
    fs::create_dir_all(&public).expect("fixture");
    fs::write(
        leptos.join("index.html"),
        "<!doctype html><link rel=\"stylesheet\" href=\"{{CSS}}\"><script type=\"module\" src=\"{{PKG}}/aac_web.js\"></script>",
    )
    .expect("fixture");
    fs::write(leptos.join("style/app.css"), "body{}").expect("fixture");
    fs::write(leptos.join("fonts/MartianMono.ttf"), "font").expect("fixture");
    fs::write(leptos.join("fonts/OFL-MartianMono.txt"), "license").expect("fixture");
    fs::copy(
        root().join("web-dashboard/public/bridge.js"),
        public.join("bridge.js"),
    )
    .expect("fixture");
    fs::copy(
        root().join("web-dashboard/public/sw-route.js"),
        public.join("sw-route.js"),
    )
    .expect("fixture");
    fs::write(public.join("sw.js"), "var BUILD_ID = '__AAC_BUILD_ID__';").expect("fixture");
    fs::write(
        public.join("sw-route.js"),
        aac_xtask::sw_route::render().expect("fixture"),
    )
    .expect("fixture");
    fs::write(public.join("computers.json"), "[]").expect("fixture");
    fs::create_dir_all(checkout.join("crates/aac-num/src")).expect("fixture");
    fs::write(
        checkout.join("crates/aac-num/Cargo.toml"),
        "[package]\nname = \"aac-num\"\n",
    )
    .expect("fixture");
    fs::write(
        checkout.join("crates/aac-num/src/lib.rs"),
        "// the number layer the pages print with\n",
    )
    .expect("fixture");
    let pricing = checkout.join("crates/aac-views/src/pricing/data.json");
    fs::create_dir_all(pricing.parent().expect("fixture")).expect("fixture");
    fs::write(&pricing, "{\"registry\":{},\"aliases\":{}}").expect("fixture");
}

/// A complete, internally valid dashboard in `dir` whose source and shell stamps are `root`'s own,
/// as a build of that checkout leaves them.
fn stamped_dashboard(root: &Path, dir: &Path) -> Value {
    let id = sha(&[0, 97, 115, 109, 1, 0, 0, 0]);
    let id = &id[..12];
    ui_source_fixture(root);
    let mut m = ui_fixture(dir, id, "000000000000");
    let shell = {
        let app =
            aac_xtask::ui::staged_app_files(&root.join("web-dashboard/leptos"), id).expect("app");
        aac_xtask::ui::shell_fingerprint(&root.join("web-dashboard/public"), &app).expect("shell")
    };
    let hash = shell["sha256"].as_str().expect("shell hash");
    let shell_id = &hash[..12];
    let list =
        aac_xtask::ui::precache_list(&aac_xtask::ui::list_files(dir).expect("files"), b"body{}");
    fs::write(
        dir.join("sw.js"),
        format!(
            "var BUILD_ID = '{shell_id}';\nvar PRECACHE = {};",
            serde_json::to_string(&list).expect("precache")
        ),
    )
    .expect("fixture");
    m["source"] = aac_xtask::ui::leptos_fingerprint(root).expect("source");
    m["shellBuildId"] = json!(shell_id);
    m["shell"] = shell;
    m["files"] = json!(aac_xtask::ui::packaged_files(dir).expect("files"));
    fs::write(dir.join("ui-build-manifest.json"), m.to_string()).expect("fixture");
    m
}
#[cfg(unix)]
#[test]
fn container_package_requires_the_current_local_scanner() {
    use aac_xtask::{build, release::verify_packaged_artifacts};
    let dir = tempfile::tempdir().expect("fixture");
    let checkout = dir.path().join("checkout");
    let source = checkout.join("native/aac-usage");
    fs::create_dir_all(source.join(".cargo")).expect("config folder");
    fs::create_dir_all(source.join("src")).expect("source folder");
    for file in ["Cargo.lock", "rust-toolchain.toml", ".cargo/config.toml"] {
        fs::write(source.join(file), "").expect("build input");
    }
    fs::write(
        source.join("Cargo.toml"),
        "[package]\nversion = \"0.1.0\"\n",
    )
    .expect("manifest");
    fs::write(
        source.join("src/protocol.rs"),
        "pub const PROTOCOL: u64 = 7;\n",
    )
    .expect("protocol");

    let package = dir.path().join("package");
    let ui = package.join("dist/ui");
    fs::create_dir_all(&ui).expect("fixture");
    let id = sha(&[0, 97, 115, 109, 1, 0, 0, 0]);
    ui_fixture(&ui, &id[..12], "123456789abc");
    let scanner = package.join("dist/native/aac-usage");
    let target = build::local_target().expect("target");
    let binary = format!("{target}/{}", build::Kind::Usage.binary(target));
    fs::create_dir_all(scanner.join(target)).expect("fixture");
    let record = scanner.join("manifest.json");
    build::write_json(&record, &json!({"name":"aac-usage-scan","targets":{}})).expect("manifest");
    let error =
        verify_packaged_artifacts(&checkout, &package).expect_err("no scanner for this host");
    assert!(error.to_string().contains("scanner entry"), "{error}");

    let answer = json!({"name":"aac-usage-scan","target":target,"version":"0.1.0","protocol":7});
    let script = format!("#!/bin/sh\nprintf '%s\\n' '{answer}'\n");
    fs::write(scanner.join(&binary), &script).expect("scanner");
    build::mode(&scanner.join(&binary), 0o755).expect("executable");
    let mut manifest = json!({
        "name": "aac-usage-scan",
        "version": "0.1.0",
        "protocol": 7,
        "sourceSha256": build::source_hash(&checkout, build::Kind::Usage).expect("source hash"),
        "targets": {target: {"file": binary, "sha256": sha(script.as_bytes()), "size": script.len()}}
    });
    build::write_json(&record, &manifest).expect("manifest");
    verify_packaged_artifacts(&checkout, &package).expect("valid package");

    let source_hash = manifest["sourceSha256"].clone();
    manifest["sourceSha256"] = json!("stale-but-internally-consistent");
    build::write_json(&record, &manifest).expect("stale manifest");
    let error = verify_packaged_artifacts(&checkout, &package).expect_err("stale scanner");
    assert!(
        error.to_string().contains("current source or protocol"),
        "{error}"
    );
    manifest["sourceSha256"] = source_hash;
    build::write_json(&record, &manifest).expect("restore manifest");

    fs::write(scanner.join(&binary), b"corrupt").expect("fixture");
    let error = verify_packaged_artifacts(&checkout, &package).expect_err("corrupt scanner");
    assert!(
        error.to_string().contains("does not match its manifest"),
        "{error}"
    );
}

#[test]
fn bundle_complete_fixture_oracle() {
    let dir = scratch();
    let id = sha(&[0, 97, 115, 109, 1, 0, 0, 0]);
    let id = &id[..12];
    let shell = "123456789abc";
    let m = ui_fixture(&dir, id, shell);
    let pkg = dir.join(format!("pkg/{id}"));
    let actual = bundle::verify(&dir).expect("fixture");
    assert_eq!(actual["manifest"], m);
    let baseline: Value =
        serde_json::from_str(include_str!("fixtures/bundle-size-baseline.json")).expect("fixture");
    // Measured gzipped bytes of the whole fixture bundle from the reviewed Node oracle capture.
    assert_eq!(
        actual["totalSize"].clone(),
        baseline["rustGzipBytes"].clone(),
        "whole-bundle gzipped bytes"
    );
    let mut seed = 123456789u32;
    let css = (0..600_000)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            b'A' + (seed % 26) as u8
        })
        .collect::<Vec<_>>();
    let original_sw = fs::read(dir.join("sw.js")).expect("fixture");
    fs::write(dir.join("app/app.css"), css).expect("fixture");
    let oversized_css = fs::read(dir.join("app/app.css")).expect("fixture");
    let oversized_list = aac_xtask::ui::precache_list(
        &aac_xtask::ui::list_files(&dir).expect("fixture"),
        &oversized_css,
    );
    fs::write(
        dir.join("sw.js"),
        format!(
            "var BUILD_ID = '{shell}';\nvar PRECACHE = {};",
            serde_json::to_string(&oversized_list).expect("fixture")
        ),
    )
    .expect("fixture");
    assert!(
        bundle::verify(&dir)
            .expect_err("invalid bundle must be rejected")
            .to_string()
            .starts_with("Bundle entry too large: app/app.css")
    );
    fs::write(dir.join("app/app.css"), b"body{}").expect("fixture");
    fs::write(dir.join("sw.js"), original_sw.clone()).expect("fixture");
    // The shell file the frame head links keeps its own gzipped cap (32 KiB).
    {
        let (file, bytes) = ("status-bar.css", 40 * 1024usize);
        fs::write(dir.join("status-bar.css"), b"body{}").expect("fixture");
        let mut seed = 987_654_321u32;
        let big = (0..bytes)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                (seed >> 24) as u8
            })
            .collect::<Vec<_>>();
        fs::write(dir.join(file), &big).expect("fixture");
        let list = aac_xtask::ui::precache_list(
            &aac_xtask::ui::list_files(&dir).expect("fixture"),
            b"body{}",
        );
        fs::write(
            dir.join("sw.js"),
            format!(
                "var BUILD_ID = '{shell}';\nvar PRECACHE = {};",
                serde_json::to_string(&list).expect("fixture")
            ),
        )
        .expect("fixture");
        modes(&dir);
        let message = format!("Bundle entry too large: {file}");
        assert!(
            bundle::verify(&dir)
                .expect_err("an oversized shell file must be rejected")
                .to_string()
                .starts_with(&message)
        );
    }
    fs::write(dir.join("status-bar.css"), b"body{}").expect("fixture");
    fs::write(dir.join("sw.js"), original_sw).expect("fixture");
    let variants = aac_xtask::ui::precompress_ui(&dir).expect("fixture");
    assert!(!variants.is_empty());
    let mut compressed_manifest = m.clone();
    compressed_manifest["precompressed"] = json!(variants);
    fs::write(
        dir.join("ui-build-manifest.json"),
        compressed_manifest.to_string(),
    )
    .expect("fixture");
    modes(&dir);
    assert!(bundle::verify(&dir).is_ok());
    // One word changed inside a file under the precompression floor: no precompressed row covers
    // it, so the file table is the only check that sees it, and it names the file.
    fs::write(dir.join("sw-route.js"), b"router!").expect("fixture");
    let drift = "A packaged dashboard file does not match its build manifest: sw-route.js.";
    assert_eq!(
        bundle::verify(&dir)
            .expect_err("a drifted packaged file must be refused")
            .to_string(),
        drift
    );
    fs::write(dir.join("sw-route.js"), b"route").expect("fixture");
    assert!(bundle::verify(&dir).is_ok());
    let variant = variants[0]["file"].as_str().expect("fixture");
    fs::write(dir.join(variant), b"corrupt").expect("fixture");
    assert_eq!(
        bundle::verify(&dir)
            .expect_err("invalid bundle must be rejected")
            .to_string(),
        "A precompressed dashboard file does not match its build manifest."
    );
    fs::write(pkg.join("aac_web_bg.wasm"), b"corrupt").expect("fixture");
    assert!(bundle::verify(&dir).is_err());
}

#[test]
fn one_file_policy_oracle() {
    let files = json!([
        [
            "crates/x/src/a.rs",
            "fn f() { File::open(p); }\n#[cfg(test)]\nmod tests { fn t() { fs::write(p, br\"\\\"); } }\nfn g() { fs::read(p); }\n"
        ],
        ["crates/aac-files/src/lib.rs", "fs::write(p, b\"x\");"]
    ]);
    let code = "import {scan} from './crates/aac-xtask/tests/oracles/one-file-policy.mjs'; console.log(JSON.stringify(scan(JSON.parse(process.argv[1]),[],{})))";
    let o = Command::new("node")
        .current_dir(root())
        .args(["--input-type=module", "-e", code, &files.to_string()])
        .output()
        .expect("fixture");
    assert!(o.status.success());
    let expected: Value = serde_json::from_slice(&o.stdout).expect("fixture");
    let files: Vec<(String, String)> = serde_json::from_value(files).expect("fixture");
    assert_eq!(
        aac_xtask::file_policy::scan(&files, &json!([]), &json!({})),
        expected
    );
    let op = "fn f() { File::open(p); }\n";
    let receipt = json!({"crates/x/src/a.rs":{"reason":"An explicitly pinned existing file operation with no extra copies.","uses":[format!("File::open:{}",sha(op.trim().as_bytes()))]}});
    let actual = aac_xtask::file_policy::scan(
        &[("crates/x/src/a.rs".into(), op.repeat(2))],
        &json!([]),
        &receipt,
    );
    assert_eq!(actual["violations"].as_array().expect("fixture").len(), 1);
    assert!(actual["stale"].as_array().expect("fixture").is_empty());
}
#[test]
fn quickstart_detects_drift() {
    let dir = scratch();
    fs::create_dir_all(dir.join("docs")).expect("fixture");
    fs::create_dir(dir.join("docker")).expect("fixture");
    let snippet = "<!-- quickstart-snippet-start -->\nexample\n<!-- quickstart-snippet-end -->\n";
    for f in [
        "docs/quickstart-snippet.md",
        "README.md",
        "docker/README.md",
    ] {
        fs::write(dir.join(f), snippet).expect("fixture");
    }
    assert!(guards::quickstart(&dir).is_ok());
    fs::write(dir.join("README.md"), snippet.replace("example", "drift")).expect("fixture");
    assert!(guards::quickstart(&dir).is_err());
}

#[test]
fn repository_file_policy_matches_node() {
    let root = root();
    let mut files = Vec::new();
    for group in ["crates", "native"] {
        let mut crates = fs::read_dir(root.join(group))
            .expect("fixture")
            .map(|e| e.expect("fixture"))
            .collect::<Vec<_>>();
        crates.sort_by_key(|e| e.file_name());
        for c in crates {
            let src = c.path().join("src");
            if src.is_dir() {
                for relative in aac_xtask::ui::list_files(&src).expect("fixture") {
                    if relative.ends_with(".rs") {
                        let file = src.join(&relative);
                        files.push((
                            file.strip_prefix(&root)
                                .expect("fixture")
                                .to_string_lossy()
                                .replace('\\', "/"),
                            fs::read_to_string(file).expect("fixture"),
                        ));
                    }
                }
            }
        }
    }
    let scratch = scratch();
    let input = scratch.join("inputs.json");
    fs::write(&input, serde_json::to_vec(&files).expect("fixture")).expect("fixture");
    let output=Command::new("node").current_dir(&root).args(["--input-type=module","-e","import {scan,ALLOWLIST} from './crates/aac-xtask/tests/oracles/one-file-policy.mjs';import fs from 'node:fs';console.log(JSON.stringify(scan(JSON.parse(fs.readFileSync(process.argv[1])),ALLOWLIST,JSON.parse(fs.readFileSync('crates/aac-xtask/tests/oracles/one-file-cut-receipt.json')))))"]).arg(input).output().expect("fixture");
    assert!(output.status.success());
    let expected: Value = serde_json::from_slice(&output.stdout).expect("fixture");
    let policy: Value =
        serde_json::from_str(include_str!("../src/file-policy.json")).expect("fixture");
    assert_eq!(
        aac_xtask::file_policy::scan(&files, &policy["allowlist"], &policy["receipt"]),
        expected
    );
}

#[test]
fn the_repository_carries_no_blocked_personal_detail() {
    assert_eq!(
        guards::personal(&root()).expect("fixture"),
        Vec::<Value>::new()
    );
}
#[test]
fn repository_docs_guard_matches_node() {
    let o = Command::new("node")
        .current_dir(root())
        .arg("tests/docs/documentation-freshness.js")
        .output()
        .expect("fixture");
    let stderr = String::from_utf8_lossy(&o.stderr);
    let expected: Vec<String> = stderr
        .lines()
        .filter_map(|line| line.strip_prefix("    ").map(str::to_owned))
        .collect();
    assert_eq!(
        json!(guards::docs(&root()).expect("fixture")),
        json!(expected),
        "oracle stderr: {stderr}"
    );
    assert_eq!(o.status.success(), expected.is_empty());
}
/// A view of the real tree with only `src/` planted, so the retirement rule can be seen alone.
#[cfg(unix)]
#[test]
fn docs_rejects_a_returning_typescript_tree() {
    let real = root();
    let dir = scratch();
    for entry in fs::read_dir(&real).expect("fixture") {
        let entry = entry.expect("fixture");
        std::os::unix::fs::symlink(entry.path(), dir.join(entry.file_name())).expect("fixture");
    }
    assert!(guards::docs(&dir).expect("fixture").is_empty());
    fs::create_dir(dir.join("src")).expect("fixture");
    assert_eq!(
        guards::docs(&dir).expect("fixture"),
        vec!["src/ is retired; the product is Rust, Leptos and the native bars".to_owned()]
    );
}
#[test]
fn installed_dashboard_accepts_a_complete_package_and_names_each_gap() {
    let dir = scratch();
    let suffix = if cfg!(windows) { ".exe" } else { "" };
    let mut bin = serde_json::Map::new();
    for name in aac_xtask::release::COMMANDS {
        bin.insert(
            (*name).to_owned(),
            json!(format!("dist/native/{name}{suffix}")),
        );
    }
    let mut paths: Vec<String> = bin
        .values()
        .map(|v| v.as_str().expect("fixture").to_owned())
        .collect();
    paths.push(format!("dist/native/aac-http{suffix}"));
    paths.push("dist/ui/app/index.html".into());
    for path in &paths {
        let file = dir.join(path);
        fs::create_dir_all(file.parent().expect("fixture")).expect("fixture");
        fs::write(file, "payload").expect("fixture");
    }
    fs::write(dir.join("package.json"), json!({ "bin": bin }).to_string()).expect("fixture");
    // The retired terminal sign-in entry is no longer a required payload.
    aac_xtask::release::installed_dashboard(&dir).expect("complete package");
    // A present but empty payload is named.
    fs::write(dir.join("dist/ui/app/index.html"), "").expect("fixture");
    assert_eq!(
        aac_xtask::release::installed_dashboard(&dir)
            .expect_err("fixture")
            .to_string(),
        "Incomplete dashboard package: dist/ui/app/index.html"
    );
    // A missing payload fails; the error is the stat's.
    fs::remove_file(dir.join("dist/ui/app/index.html")).expect("fixture");
    assert!(aac_xtask::release::installed_dashboard(&dir).is_err());
    // Metadata naming another path stops before any payload is read.
    fs::write(
        dir.join("package.json"),
        json!({"bin":{"ai-account-center":"dist/native/elsewhere"}}).to_string(),
    )
    .expect("fixture");
    assert_eq!(
        aac_xtask::release::installed_dashboard(&dir)
            .expect_err("fixture")
            .to_string(),
        "Dashboard command metadata is invalid for this platform: ai-account-center"
    );
}
/// A scanner an earlier build left at another target's path has no manifest entry, so staging skips
/// it; a listed scanner whose bytes changed stops the copy by name.
#[test]
fn staging_copies_only_the_scanner_files_their_manifests_list() {
    let dir = scratch();
    let root = dir.join("checkout");
    let local = root.join("dist/native/aac-usage/x86_64-unknown-linux-gnu");
    let mac = root.join("dist/native/aac-usage/aarch64-apple-darwin");
    fs::create_dir_all(&local).expect("fixture");
    fs::create_dir_all(&mac).expect("fixture");
    fs::write(
        root.join("package.json"),
        json!({"name": "fixture", "files": ["dist/"]}).to_string(),
    )
    .expect("fixture");
    let bytes = b"current scanner";
    fs::write(local.join("aac-usage-scan"), bytes).expect("fixture");
    fs::write(
        root.join("dist/native/aac-usage/manifest.json"),
        json!({
            "name": "aac-usage-scan",
            "version": "fixture",
            "targets": {"x86_64-unknown-linux-gnu": {
                "file": "x86_64-unknown-linux-gnu/aac-usage-scan",
                "sha256": sha(bytes),
                "size": bytes.len()
            }}
        })
        .to_string(),
    )
    .expect("fixture");
    fs::write(mac.join("aac-usage-scan"), b"inert leftover").expect("fixture");
    let dest = dir.join("stage");
    aac_xtask::release::copy_package(&root, &dest).expect("fixture");
    assert!(dest.join("dist/native/aac-usage/manifest.json").is_file());
    assert!(
        dest.join("dist/native/aac-usage/x86_64-unknown-linux-gnu/aac-usage-scan")
            .is_file()
    );
    assert!(
        !dest
            .join("dist/native/aac-usage/aarch64-apple-darwin")
            .exists(),
        "an unlisted scanner was copied"
    );
    fs::write(local.join("aac-usage-scan"), b"rebuilt elsewhere").expect("fixture");
    assert_eq!(
        aac_xtask::release::copy_package(&root, &dir.join("again"))
            .expect_err("fixture")
            .to_string(),
        "dist/native/aac-usage/x86_64-unknown-linux-gnu/aac-usage-scan does not match its manifest."
    );
}
/// Astra review row 1: the stager copied whatever `dist/ui` held, and a file under the
/// precompression floor had no hash to compare, so a one-label drift shipped. The staging boundary
/// now verifies the packaged dashboard before it copies anything, and names what is wrong.
#[test]
fn staging_verifies_the_packaged_dashboard() {
    let dir = scratch();
    let root = dir.join("checkout");
    let ui = root.join("dist/ui");
    fs::create_dir_all(&ui).expect("fixture");
    fs::write(
        root.join("package.json"),
        json!({"name": "fixture", "files": ["dist/"]}).to_string(),
    )
    .expect("fixture");
    let m = stamped_dashboard(&root, &ui);
    fs::write(ui.join("sw-route.js"), b"router!").expect("fixture");
    assert_eq!(
        aac_xtask::release::stage(&root, &dir.join("stage"), None)
            .expect_err("a drifted packaged file may not be staged")
            .to_string(),
        "A packaged dashboard file does not match its build manifest: sw-route.js."
    );
    assert!(
        !dir.join("stage").exists(),
        "a refused staging left a package behind"
    );
    fs::write(ui.join("sw-route.js"), b"route").expect("fixture");
    // A file the manifest no longer names is the same hole from the other side.
    let mut missing = m.clone();
    let rows = missing["files"]
        .as_array()
        .expect("fixture")
        .iter()
        .filter(|e| e["path"] != "status-bar.css")
        .cloned()
        .collect::<Vec<_>>();
    missing["files"] = json!(rows);
    fs::write(ui.join("ui-build-manifest.json"), missing.to_string()).expect("fixture");
    assert_eq!(
        aac_xtask::release::stage(&root, &dir.join("stage"), None)
            .expect_err("a packaged file the manifest does not name may not be staged")
            .to_string(),
        "The packaged dashboard manifest does not name every packaged file. (status-bar.css)"
    );
    fs::write(ui.join("ui-build-manifest.json"), m.to_string()).expect("fixture");
    // A verified dashboard passes the new check and staging continues to the scanner it requires.
    let error = aac_xtask::release::stage(&root, &dir.join("stage"), None)
        .expect_err("this fixture has no usage-log scanner")
        .to_string();
    assert!(
        error.starts_with("Missing the usage-log scanner folder"),
        "{error}"
    );
}
/// B6: `bundle::verify` accepts a complete dashboard from an older source tree, so a schema-3
/// payload built before a source or shell edit could ship beside current native bits. Staging
/// compares both stamps with the checkout it is staging from.
#[test]
fn staging_refuses_a_complete_dashboard_from_an_older_source_tree() {
    let dir = scratch();
    let root = dir.join("checkout");
    let ui = root.join("dist/ui");
    fs::create_dir_all(&ui).expect("fixture");
    fs::write(
        root.join("package.json"),
        json!({"name": "fixture", "files": ["dist/"]}).to_string(),
    )
    .expect("fixture");
    stamped_dashboard(&root, &ui);
    // The bundle and both stamps are current, so the first stop is the scanner this fixture lacks.
    let fresh = aac_xtask::release::stage(&root, &dir.join("stage"), None)
        .expect_err("this fixture has no usage-log scanner")
        .to_string();
    assert!(
        fresh.starts_with("Missing the usage-log scanner folder"),
        "{fresh}"
    );
    // A shared source the stamp covers changes: the bundle stays valid, the source stamp does not.
    let shared = root.join("crates/aac-num/src/lib.rs");
    let original = fs::read(&shared).expect("fixture");
    fs::write(&shared, "// a number the pages print differently\n").expect("fixture");
    assert_eq!(
        aac_xtask::release::stage(&root, &dir.join("stage"), None)
            .expect_err("a dashboard built from other sources may not be staged")
            .to_string(),
        "Dashboard source changed after the build. Run cargo run -p aac-xtask -- build ui."
    );
    fs::write(&shared, &original).expect("fixture");
    // A shell file changes: the source stamp still matches, the shell stamp does not.
    fs::write(
        root.join("web-dashboard/public/copied-page.mjs"),
        "export const copied = 0;\n",
    )
    .expect("fixture");
    assert_eq!(
        aac_xtask::release::stage(&root, &dir.join("stage"), None)
            .expect_err("a dashboard with an older shell may not be staged")
            .to_string(),
        "Dashboard shell changed after the build. Run cargo run -p aac-xtask -- build ui."
    );
    // A table the runtime embeds is a source input, so a table-only edit is stale too (B5).
    fs::remove_file(root.join("web-dashboard/public/copied-page.mjs")).expect("fixture");
    let table = root.join("crates/aac-views/src/pricing/data.json");
    fs::write(
        &table,
        "{\"registry\":{\"claude-opus-4-5\":{}},\"aliases\":{}}",
    )
    .expect("fixture");
    assert_eq!(
        aac_xtask::release::stage(&root, &dir.join("stage"), None)
            .expect_err("a table-only edit rolls the source stamp")
            .to_string(),
        "Dashboard source changed after the build. Run cargo run -p aac-xtask -- build ui."
    );
}
/// The documented installer stages through that stager, not through a copy loop that follows links.
#[test]
fn the_documented_installer_stages_through_the_rust_stager() {
    let script = fs::read_to_string(root().join("scripts/dev-install.sh")).expect("fixture");
    assert!(
        script.contains("cargo run --locked -q -p aac-xtask -- release stage"),
        "dev-install.sh must stage through the Rust stager"
    );
    assert!(!script.contains("stage-dashboard-package"));
    // The Node stager is retired: staging belongs to the Rust stager alone, so the script that
    // followed a link out of the checkout no longer exists at all.
    assert!(
        !root().join("scripts/stage-dashboard-package.js").exists(),
        "the retired Node stager must not come back"
    );
}
/// Astra review row 3: one build-output link selected a source outside the checkout. The stager the
/// installer now runs refuses it before anything is copied.
#[cfg(unix)]
#[test]
fn staging_refuses_a_build_output_link_that_resolves_outside_the_checkout() {
    use std::os::unix::fs::symlink;
    let dir = scratch();
    let root = dir.join("checkout");
    let outside = dir.join("outside");
    fs::create_dir_all(root.join("dist/ui")).expect("fixture");
    fs::create_dir_all(&outside).expect("fixture");
    fs::write(outside.join("secret.css"), "fixture").expect("fixture");
    fs::write(
        root.join("package.json"),
        json!({"name": "fixture", "files": ["dist/"]}).to_string(),
    )
    .expect("fixture");
    symlink(outside.join("secret.css"), root.join("dist/ui/asset.css")).expect("fixture");
    let error = aac_xtask::release::copy_package(&root, &dir.join("stage"))
        .expect_err("a build-output link out of the checkout is not a package source")
        .to_string();
    assert!(
        error.contains("resolves outside the source checkout"),
        "{error}"
    );
    assert!(!dir.join("stage/dist/ui/asset.css").exists());
}
fn git_in(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_owned()
}

#[test]
fn source_lineage_records_commits_main_membership_and_untracked_inputs() {
    let scope = scratch();
    let origin = scope.join("origin.git");
    let repo = scope.join("repo");
    let other = scope.join("other");
    git_in(
        &scope,
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            origin.to_str().expect("fixture"),
        ],
    );
    fs::create_dir_all(repo.join("crates")).expect("fixture");
    fs::create_dir_all(repo.join("scripts")).expect("fixture");
    git_in(&repo, &["init", "-q", "-b", "main"]);
    git_in(&repo, &["config", "user.name", "fixture"]);
    git_in(&repo, &["config", "user.email", "fixture@example.invalid"]);
    git_in(
        &repo,
        &["remote", "add", "origin", origin.to_str().expect("fixture")],
    );
    fs::write(repo.join("crates/a.rs"), "pub const A: u8 = 1;\n").expect("fixture");
    fs::write(repo.join("scripts/build.js"), "module.exports = 1;\n").expect("fixture");
    git_in(&repo, &["add", "."]);
    git_in(&repo, &["commit", "-q", "-m", "first"]);
    let first = git_in(&repo, &["rev-parse", "HEAD"]);
    git_in(&repo, &["push", "-q", "origin", "main"]);
    assert_eq!(lineage::read_source(&repo).expect("source")["onMain"], true);

    git_in(&repo, &["checkout", "-q", "-b", "fix/branch"]);
    fs::write(repo.join("crates/b.rs"), "pub const B: u8 = 2;\n").expect("fixture");
    git_in(&repo, &["add", "."]);
    git_in(&repo, &["commit", "-q", "-m", "second"]);
    let second = git_in(&repo, &["rev-parse", "HEAD"]);
    // An untracked file outside the package inputs is not an uncommitted change.
    fs::write(repo.join("notes.txt"), "scratch\n").expect("fixture");
    let mut source = lineage::read_source(&repo).expect("source");
    source.as_object_mut().expect("object").remove("builtAt");
    assert_eq!(
        source,
        json!({"version":1,"commit":second,"branch":"fix/branch","dirty":false,"onMain":false,"shallow":false,"lineage":[second.clone(),first.clone()]})
    );
    let require_landed = |expected: &str| {
        lineage::require_landed(
            &repo,
            &lineage::read_source(&repo).expect("source"),
            expected,
        )
    };
    assert_eq!(
        require_landed(&second).expect_err("landed").to_string(),
        "Wait for origin/main to contain the release before staging"
    );
    // Merged and pushed from another clone: the stale origin/main ref is refreshed once, even
    // when this clone's fetch mapping does not include main.
    git_in(
        &repo,
        &[
            "config",
            "remote.origin.fetch",
            "+refs/heads/other:refs/remotes/origin/other",
        ],
    );
    git_in(
        &scope,
        &[
            "clone",
            "-q",
            origin.to_str().expect("fixture"),
            other.to_str().expect("fixture"),
        ],
    );
    git_in(
        &other,
        &["fetch", "-q", repo.to_str().expect("fixture"), "fix/branch"],
    );
    git_in(&other, &["merge", "-q", "--ff-only", "FETCH_HEAD"]);
    git_in(&other, &["push", "-q", "origin", "main"]);
    assert_eq!(lineage::read_source(&repo).expect("source")["onMain"], true);
    assert_eq!(
        require_landed(&second).expect_err("landed").to_string(),
        "Use a clean landed release checkout"
    );
    fs::rename(repo.join("notes.txt"), scope.join("notes.txt")).expect("fixture");
    require_landed(&second).expect("clean landed");
    assert_eq!(
        require_landed(&first).expect_err("landed").to_string(),
        "Check out the exact landed release commit"
    );
    fs::write(repo.join("crates/c.rs"), "pub const C: u8 = 3;\n").expect("fixture");
    assert_eq!(lineage::read_source(&repo).expect("source")["dirty"], true);
    // Only the top of the checkout reads as its source.
    assert_eq!(lineage::read_source(&repo.join("crates")), None);
    // Deleting a whole tracked input directory is an uncommitted change too.
    fs::remove_file(repo.join("crates/c.rs")).expect("fixture");
    assert_eq!(lineage::read_source(&repo).expect("source")["dirty"], false);
    fs::remove_dir_all(repo.join("crates")).expect("fixture");
    assert_eq!(lineage::read_source(&repo).expect("source")["dirty"], true);
}

#[test]
fn source_dirty_follows_only_package_inputs() {
    let dir = scratch();
    let git = |args: &[&str]| {
        let o = Command::new("git")
            .arg("-C")
            .arg(&dir)
            .args(args)
            .output()
            .expect("fixture");
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    };
    git(&["init", "-q", "-b", "topic/x"]);
    git(&[
        "-c",
        "user.name=fixture",
        "-c",
        "user.email=fixture@example.invalid",
        "commit",
        "-q",
        "--allow-empty",
        "-m",
        "init",
    ]);
    fs::create_dir_all(dir.join("scripts")).expect("fixture");
    fs::write(dir.join("scripts/a.js"), "x").expect("fixture");
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=fixture",
        "-c",
        "user.email=fixture@example.invalid",
        "commit",
        "-q",
        "-m",
        "scripts",
    ]);
    let dirty = || lineage::read_source(&dir).expect("source")["dirty"].clone();
    assert_eq!(dirty(), json!(false));
    // src/ and tsconfig.json left with the TypeScript server; they are no longer package inputs.
    fs::create_dir_all(dir.join("src")).expect("fixture");
    fs::write(dir.join("src/server.ts"), "x").expect("fixture");
    fs::write(dir.join("tsconfig.json"), "{}").expect("fixture");
    assert_eq!(dirty(), json!(false));
    fs::write(dir.join("scripts/b.js"), "x").expect("fixture");
    assert_eq!(dirty(), json!(true));
}
/// The Rust policy is the retained oracle's own allowlist and receipt.
#[test]
fn file_policy_data_matches_retained_script() {
    let policy: Value =
        serde_json::from_str(include_str!("../src/file-policy.json")).expect("fixture");
    let allow = node_module(
        "import {ALLOWLIST} from './crates/aac-xtask/tests/oracles/one-file-policy.mjs';console.log(JSON.stringify(ALLOWLIST));",
    );
    assert_eq!(policy["allowlist"], allow);
    let receipt: Value = serde_json::from_slice(
        &fs::read(root().join("crates/aac-xtask/tests/oracles/one-file-cut-receipt.json"))
            .expect("fixture"),
    )
    .expect("fixture");
    assert_eq!(policy["receipt"], receipt);
}

/// `check wire-words --check` reproduces the committed table and its live-source fingerprints
/// byte for byte; the table ships (agent pin) so a silent reordering is a product change.
#[test]
fn wire_words_match_committed_table() {
    aac_xtask::wire_words::run(&root(), &["--check".to_owned()])
        .expect("the committed wire vocabulary is current");
}
