//! Native build regression checks; only fixture data is written.
use aac_xtask::{
    build::{self, Kind},
    ui,
};
use serde_json::{Value, json};
use std::{fs, path::PathBuf, process::Command};
fn root() -> PathBuf {
    std::env::var_os("AAC_X1_REPO")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."))
}
#[test]
fn copy_only_filters_stale_sources_and_mixed_protocols() {
    let fixture = tempfile::tempdir().expect("fixture");
    let r = fixture.path();
    let c = r.join("native/aac-usage");
    fs::create_dir_all(c.join(".cargo")).expect("config");
    fs::create_dir_all(c.join("src")).expect("src");
    for p in ["Cargo.lock", "rust-toolchain.toml", ".cargo/config.toml"] {
        fs::write(c.join(p), "").expect("input");
    }
    fs::write(c.join("Cargo.toml"), "[package]\nversion = \"0.1.0\"\n").expect("manifest");
    fs::write(c.join("src/protocol.rs"), "pub const PROTOCOL: u64 = 7;\n").expect("protocol");
    let hash = build::source_hash(r, Kind::Usage).expect("hash");
    for (n, target) in build::TARGETS.iter().enumerate() {
        let bin = Kind::Usage.binary(target);
        let file = c.join("prebuilt").join(target).join(&bin);
        fs::create_dir_all(file.parent().expect("parent")).expect("folder");
        fs::write(&file, b"fixture").expect("binary");
        build::write_json(&file.with_file_name(format!("{bin}.json")),&json!({"sourceSha256":if n==1{"stale"}else{&hash},"sha256":if n==2{"wrong".into()}else{build::sha(b"fixture")},"protocol":if n==3{8}else{7},"size":7})).expect("note");
    }
    let m = build::copy_only(r, Kind::Usage).expect("stage");
    assert_eq!(m["targets"].as_object().expect("targets").len(), 1);
    assert!(m["targets"][build::TARGETS[0]].is_object());
    let oracle: Value =
        serde_json::from_str(include_str!("fixtures/build-oracle.json")).expect("legacy output");
    assert_eq!(
        fs::read_to_string(r.join("dist/native/aac-usage/manifest.json")).expect("manifest"),
        oracle["scanManifest"]
            .as_str()
            .expect("legacy scanner manifest")
    );
}

#[test]
fn agent_source_hash_ignores_unrelated_lock_edits_and_tracks_closure_changes() {
    let fixture = tempfile::tempdir().expect("fixture");
    let r = fixture.path();
    let write = |rel: &str, content: &str| {
        let path = r.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("dirs");
        }
        fs::write(path, content).expect("write");
    };
    for rel in ["Cargo.toml", "rust-toolchain.toml", ".cargo/config.toml"] {
        write(rel, "stub\n");
    }
    for crate_dir in [
        "crates/aac-agent",
        "crates/aac-core",
        "crates/aac-files",
        "crates/aac-num",
        "crates/aac-presentation",
        "crates/aac-protocol",
        "crates/aac-providers",
        "crates/aac-status",
        "native/aac-usage",
    ] {
        let name = crate_dir.rsplit('/').next().expect("crate name");
        write(
            &format!("{crate_dir}/Cargo.toml"),
            &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n"),
        );
        write(&format!("{crate_dir}/src/lib.rs"), "// fixture\n");
    }
    for rel in [
        "config/private-files.json",
        "config/tables/providers.json",
        "config/tables/tools.json",
        "config/tables/hosts.json",
        "config/tables/antigravity-columns.json",
        "config/tables/agent-transport-policy.json",
        "web-dashboard/public/computers.json",
        "native/shared/secret_policy.rs",
        "tests/spec/wire-words.json",
    ] {
        write(rel, "stub\n");
    }
    let base_lock = concat!(
        "version = 4\n\n",
        "[[package]]\nname = \"aac-agent\"\nversion = \"0.1.0\"\ndependencies = [\n \"aac-config\",\n \"aac-core\",\n]\n\n",
        "[[package]]\nname = \"aac-config\"\nversion = \"0.1.0\"\ndependencies = [\n \"dev-only-yaml\",\n]\n\n",
        "[[package]]\nname = \"aac-core\"\nversion = \"0.1.0\"\ndependencies = [\n \"shared-dep\",\n]\n\n",
        "[[package]]\nname = \"aac-http\"\nversion = \"0.1.0\"\ndependencies = [\n \"aac-core\",\n]\n\n",
        "[[package]]\nname = \"dev-only-yaml\"\nversion = \"0.1.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\nchecksum = \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\n\n",
        "[[package]]\nname = \"shared-dep\"\nversion = \"1.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\nchecksum = \"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\"\n",
    );
    write("Cargo.lock", base_lock);
    let baseline = build::source_hash(r, Kind::Agent).expect("baseline");

    // Unrelated lock additions (aac-http -> tikv-jemallocator, aac-config dev-only update, and
    // aac-views adding shared-dep 0.9.0 which disambiguates aac-core's dependency spelling) with
    // CRLF line endings must keep the agent source hash unchanged.
    let unrelated_lock = concat!(
        "version = 4\r\n\r\n",
        "[[package]]\r\nname = \"aac-agent\"\r\nversion = \"0.1.0\"\r\ndependencies = [\r\n \"aac-config\",\r\n \"aac-core\",\r\n]\r\n\r\n",
        "[[package]]\r\nname = \"aac-config\"\r\nversion = \"0.1.0\"\r\ndependencies = [\r\n \"dev-only-yaml\",\r\n \"extra-yaml\",\r\n]\r\n\r\n",
        "[[package]]\r\nname = \"aac-core\"\r\nversion = \"0.1.0\"\r\ndependencies = [\r\n \"shared-dep 1.0.0\",\r\n]\r\n\r\n",
        "[[package]]\r\nname = \"aac-http\"\r\nversion = \"0.1.0\"\r\ndependencies = [\r\n \"aac-core\",\r\n \"tikv-jemallocator\",\r\n]\r\n\r\n",
        "[[package]]\r\nname = \"aac-views\"\r\nversion = \"0.1.0\"\r\ndependencies = [\r\n \"shared-dep 0.9.0\",\r\n]\r\n\r\n",
        "[[package]]\r\nname = \"dev-only-yaml\"\r\nversion = \"0.2.0\"\r\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\r\nchecksum = \"1111111111111111111111111111111111111111111111111111111111111111\"\r\n\r\n",
        "[[package]]\r\nname = \"extra-yaml\"\r\nversion = \"0.1.0\"\r\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\r\nchecksum = \"2222222222222222222222222222222222222222222222222222222222222222\"\r\n\r\n",
        "[[package]]\r\nname = \"shared-dep\"\r\nversion = \"0.9.0\"\r\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\r\nchecksum = \"3333333333333333333333333333333333333333333333333333333333333333\"\r\n\r\n",
        "[[package]]\r\nname = \"shared-dep\"\r\nversion = \"1.0.0\"\r\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\r\nchecksum = \"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\"\r\n\r\n",
        "[[package]]\r\nname = \"tikv-jemallocator\"\r\nversion = \"0.6.0\"\r\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\r\nchecksum = \"4444444444444444444444444444444444444444444444444444444444444444\"\r\n",
    );
    write("Cargo.lock", unrelated_lock);
    let after_unrelated = build::source_hash(r, Kind::Agent).expect("unrelated");
    assert_eq!(after_unrelated, baseline);

    // A checksum change in a transitive dependency of the agent closure MUST change the hash.
    write(
        "Cargo.lock",
        &base_lock.replace(
            "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
        ),
    );
    let after_dep_change = build::source_hash(r, Kind::Agent).expect("dep change");
    assert_ne!(after_dep_change, baseline);

    // Editing a source file inside the agent closure MUST change the hash.
    write("Cargo.lock", base_lock);
    assert_eq!(
        build::source_hash(r, Kind::Agent).expect("restored"),
        baseline
    );
    write("crates/aac-core/src/lib.rs", "// changed\n");
    let after_source_change = build::source_hash(r, Kind::Agent).expect("source change");
    assert_ne!(after_source_change, baseline);

    // `aac-presentation` moved `read_context` out of `aac-status`, so it is linked into the agent
    // just as that crate is: an edit there must move the pin, in both implementations.
    write("crates/aac-core/src/lib.rs", "// fixture\n");
    assert_eq!(
        build::source_hash(r, Kind::Agent).expect("restored again"),
        baseline
    );
    write(
        "crates/aac-presentation/src/read_context.rs",
        "// changed\n",
    );
    let after_presentation_change = build::source_hash(r, Kind::Agent).expect("presentation");
    assert_ne!(after_presentation_change, baseline);

    // The transport policy (`artifact_cap`) and the shared secret policy are compiled into the
    // agent with `include_str!`, so an edit to either must move the pin in both implementations.
    // `read_context` is not part of the fixture's tree: it was added above, so restoring the
    // baseline means removing it, not writing a stand-in the baseline never hashed.
    fs::remove_file(r.join("crates/aac-presentation/src/read_context.rs")).expect("restore");
    assert_eq!(
        build::source_hash(r, Kind::Agent).expect("restored"),
        baseline
    );
    write("config/tables/agent-transport-policy.json", "// changed\n");
    let after_policy_change = build::source_hash(r, Kind::Agent).expect("policy");
    assert_ne!(after_policy_change, baseline);
    write("config/tables/agent-transport-policy.json", "stub\n");
    assert_eq!(
        build::source_hash(r, Kind::Agent).expect("restored policy"),
        baseline
    );
    write("native/shared/secret_policy.rs", "// changed\n");
    let after_secret_change = build::source_hash(r, Kind::Agent).expect("secret policy");
    assert_ne!(after_secret_change, baseline);
    write("native/shared/secret_policy.rs", "stub\n");
    assert_eq!(
        build::source_hash(r, Kind::Agent).expect("restored"),
        baseline
    );
    write("config/tables/antigravity-columns.json", "// changed\n");
    assert_ne!(
        build::source_hash(r, Kind::Agent).expect("table change"),
        baseline
    );
}

#[test]
fn packaged_agents_report_missing_pins_from_the_active_catalog() {
    let root = root();
    let fixture = tempfile::tempdir().expect("fixture");
    build::write_json(
        &fixture.path().join("manifest.json"),
        &json!({"name":"aac-agent","targets":{}}),
    )
    .expect("manifest");
    let catalog = build::read_json(&root.join("config/agent-artifacts.json")).expect("catalog");
    let missing = catalog["artifacts"]
        .as_array()
        .expect("pins")
        .iter()
        .filter(|row| {
            row["file"]
                .as_str()
                .is_some_and(|file| file.starts_with("dist/agent/"))
        })
        .map(|row| row["target"].clone())
        .collect::<Vec<_>>();
    assert!(!missing.is_empty());
    assert_eq!(
        build::verify_dist(&root, Kind::Agent, fixture.path()).expect("verify"),
        json!({"present":true,"targets":[],"missing":missing})
    );
}

#[test]
fn corrupted_catalog_pin_is_rejected() {
    let r = tempfile::tempdir().expect("temp");
    let dir = r.path().join("dist/agent");
    let target = build::TARGETS[0];
    let rel = format!("{target}/aac-agent");
    fs::create_dir_all(dir.join(target)).expect("dirs");
    fs::write(dir.join(&rel), b"binary").expect("binary");
    let hash = build::sha(b"binary");
    build::write_json(&dir.join("manifest.json"),&json!({"name":"aac-agent","version":"0.1.0","targets":{target:{"file":rel,"sha256":hash,"size":6}}})).expect("manifest");
    build::write_json(&r.path().join("config/agent-artifacts.json"),&json!({"artifacts":[{"target":target,"file":format!("dist/agent/{rel}"),"sha256":hash,"version":"0.1.0"}]})).expect("valid catalog");
    assert!(build::verify_dist(r.path(), Kind::Agent, &dir).is_ok());
    build::write_json(&r.path().join("config/agent-artifacts.json"),&json!({"artifacts":[{"target":target,"file":format!("dist/agent/{rel}"),"sha256":"wrong","version":"0.1.0"}]})).expect("catalog");
    assert!(build::verify_dist(r.path(), Kind::Agent, &dir).is_err());
}
#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "off Linux the build lock is the legacy owner file, which another process's flock does not hold"
)]
fn build_lock_refuses_concurrent_holder() {
    use fs2::FileExt;
    let dir = tempfile::tempdir().expect("temp");
    let path = dir.path().join("lock");
    let held = fs::File::create(&path).expect("lock");
    held.lock_exclusive().expect("acquire");
    let blocked = ui::with_build_lock(&path, std::time::Duration::ZERO, || {
        panic!("a busy lock must not start the build");
    });
    let blocked: build::Result<()> = blocked;
    assert!(
        blocked
            .expect_err("busy")
            .to_string()
            .contains("UI build lane busy")
    );
    held.unlock().expect("release");
    let failed = ui::with_build_lock(&path, std::time::Duration::ZERO, || {
        Err::<(), _>("fixture build failed".into())
    });
    assert_eq!(
        failed.expect_err("build failure").to_string(),
        "fixture build failed"
    );
    assert!(ui::with_build_lock(&path, std::time::Duration::ZERO, || Ok(())).is_ok());
}
#[test]
fn source_hash_normalizes_crlf_but_ui_hash_does_not() {
    let dir = tempfile::tempdir().expect("temp");
    let crate_dir = dir.path().join("native/aac-usage");
    fs::create_dir_all(crate_dir.join(".cargo")).expect("config");
    fs::create_dir_all(crate_dir.join("src")).expect("src");
    for p in [
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        ".cargo/config.toml",
        "src/main.rs",
    ] {
        fs::write(crate_dir.join(p), b"a\r\nb\r\n").expect("write");
    }
    let before = build::source_hash(dir.path(), Kind::Usage).expect("hash");
    let raw = ui::fingerprint_inputs(&crate_dir, &["src".into()]).expect("raw");
    for p in [
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        ".cargo/config.toml",
        "src/main.rs",
    ] {
        fs::write(crate_dir.join(p), b"a\nb\n").expect("write");
    }
    assert_eq!(
        before,
        build::source_hash(dir.path(), Kind::Usage).expect("hash")
    );
    assert_ne!(
        raw,
        ui::fingerprint_inputs(&crate_dir, &["src".into()]).expect("raw")
    );
}
#[cfg(unix)]
#[test]
fn ui_fingerprint_rejects_parent_symlink() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().expect("temp");
    fs::create_dir(dir.path().join("real")).expect("real");
    fs::write(dir.path().join("real/config.toml"), b"config").expect("file");
    symlink("real", dir.path().join(".cargo")).expect("link");
    for input in [".cargo/config.toml", r".cargo\config.toml"] {
        assert!(ui::fingerprint_inputs(dir.path(), &[input.into()]).is_err());
    }
}
#[test]
fn owner_lock_reclaims_stale_and_preserves_live_owner() {
    let dir = tempfile::tempdir().expect("temp");
    let file = dir.path().join("owner");
    fs::write(&file, b"invalid").expect("stale");
    let owner = ui::try_owner_file(&file, 1)
        .expect("owner")
        .expect("acquired");
    assert!(ui::try_owner_file(&file, 2).expect("check").is_none());
    #[cfg(unix)]
    assert_eq!(
        build::read_json(&file).expect("owner record")["host"],
        nix::unistd::gethostname()
            .expect("kernel hostname")
            .to_string_lossy()
            .as_ref()
    );
    drop(owner);
    assert!(!file.exists());
    assert!(ui::owner_is_stale(br#"{"pid":1,"acquiredAt":0}"#, 10800001));
}
#[cfg(unix)]
#[test]
fn owner_file_is_preserved_during_contention_and_reclaimed_after_process_death() {
    use std::{
        io::{BufRead, BufReader},
        process::Stdio,
    };
    let dir = tempfile::tempdir().expect("fixture");
    let file = dir.path().join("owner");
    let mut child = Command::new("sh")
        .args([
            "-c",
            r#"printf '{"pid":%s,"acquiredAt":0}' "$$" > owner
printf 'ready\n'
read -r line"#,
        ])
        .current_dir(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("foreign owner");
    let mut ready = String::new();
    BufReader::new(child.stdout.take().expect("child stdout"))
        .read_line(&mut ready)
        .expect("owner notification");
    assert_eq!(ready, "ready\n");
    let record = fs::read(&file).expect("foreign record");
    let contended = ui::try_owner_file(&file, 1).expect("check lock");
    let held = fs::read(&file).expect("held record");
    child.kill().expect("stop foreign owner");
    child.wait().expect("reap foreign owner");
    assert!(contended.is_none());
    assert_eq!(held, record);
    let owner = ui::try_owner_file(&file, 2)
        .expect("reclaim")
        .expect("new owner");
    assert_eq!(fs::read_dir(dir.path()).expect("lock directory").count(), 1);
    drop(owner);
    assert!(ui::owner_is_stale(br#"{"pid":0,"acquiredAt":0}"#, 2));
}

#[test]
fn pinned_lock_accepts_current_versions() {
    ui::assert_pins(&root().join("web-dashboard/leptos")).expect("current pins");
    for kind in [Kind::Agent, Kind::Usage, Kind::Cursor] {
        assert!(build::version(&root(), kind).expect("version").is_string());
    }
}
/// The Cursor reader's builder is `aac-xtask`: `scripts/build-cursor-account.js` was deleted with its
/// port, so the Node-oracle test has no file to load for this kind. The walk that script defined is
/// pinned here instead - the reader's own sources, its three dependency crates and its manifests all
/// move the hash, and a crate outside that closure does not.
#[test]
fn cursor_reader_hash_tracks_its_own_and_each_dependency_source() {
    let fixture = tempfile::tempdir().expect("fixture");
    let r = fixture.path();
    for rel in [
        "native/aac-cursor-account/Cargo.toml",
        "native/aac-cursor-account/Cargo.lock",
        "native/aac-cursor-account/rust-toolchain.toml",
        "native/aac-cursor-account/.cargo/config.toml",
        "native/aac-cursor-account/src/main.rs",
        "native/aac-cursor-account/src/reader/mod.rs",
        "crates/aac-files/Cargo.toml",
        "crates/aac-files/src/lib.rs",
        "crates/aac-core/Cargo.toml",
        "crates/aac-core/src/lib.rs",
        "crates/aac-num/Cargo.toml",
        "crates/aac-num/src/lib.rs",
        "crates/aac-views/Cargo.toml",
        "crates/aac-views/src/lib.rs",
    ] {
        let path = r.join(rel);
        fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
        fs::write(&path, "// fixture\n").expect("write");
    }
    let baseline = build::source_hash(r, Kind::Cursor).expect("baseline");
    for rel in [
        "native/aac-cursor-account/src/main.rs",
        "native/aac-cursor-account/src/reader/mod.rs",
        "crates/aac-files/src/lib.rs",
        "crates/aac-core/src/lib.rs",
        "crates/aac-num/src/lib.rs",
    ] {
        fs::write(r.join(rel), "// changed\n").expect("change");
        assert_ne!(
            build::source_hash(r, Kind::Cursor).expect("changed"),
            baseline,
            "{rel} changed but the Cursor reader's pin did not"
        );
        fs::write(r.join(rel), "// fixture\n").expect("restore");
        assert_eq!(
            build::source_hash(r, Kind::Cursor).expect("restored"),
            baseline,
            "{rel} restored but the pin stayed moved"
        );
    }
    // A crate the reader does not link is outside its walk: editing it keeps the pin.
    fs::write(r.join("crates/aac-views/src/lib.rs"), "// changed\n").expect("outside");
    assert_eq!(
        build::source_hash(r, Kind::Cursor).expect("outside"),
        baseline,
        "a crate outside the reader's closure must not move its pin"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn small_compression_fixture_matches_legacy_node_bytes() {
    let fixture = tempfile::tempdir().expect("fixture");
    fs::write(
        fixture.path().join("test.js"),
        "const repeated = 'abcdefghijklmnopqrstuvwxyz';\n".repeat(100),
    )
    .expect("fixture text");
    let entries = ui::precompress_ui(fixture.path()).expect("compress");
    let actual = entries.iter().map(|entry| {
        json!({"encoding":entry["encoding"],"sha256":entry["sha256"],"bytes":entry["bytes"]})
    }).collect::<Vec<_>>();
    let oracle: Value =
        serde_json::from_str(include_str!("fixtures/build-oracle.json")).expect("legacy output");
    assert_eq!(json!(actual), oracle["compression"]);
}

#[test]
fn sw_stamp_and_wasm_name_strip_preserve_legacy_bytes() {
    let worker = "var BUILD = '__AAC_BUILD_ID__'; var PRECACHE = [/*__AAC_PRECACHE__*/];";
    let assets = vec!["/".into(), "/a$&".into()];
    assert_eq!(
        ui::stamped_sw(worker, "abcd", Some(&assets)).expect("stamp"),
        "var BUILD = 'abcd'; var PRECACHE = [\"/\",\"/a$&\"];"
    );
    assert!(ui::stamped_sw("__AAC_BUILD_ID____AAC_BUILD_ID__", "abcd", None).is_err());
    let wasm = [
        0, 97, 115, 109, 1, 0, 0, 0, 0, 5, 4, b'n', b'a', b'm', b'e', 0, 2, 1, b'x',
    ];
    assert_eq!(
        ui::strip_names(&wasm).expect("strip"),
        [0, 97, 115, 109, 1, 0, 0, 0, 0, 2, 1, b'x']
    );
    assert!(ui::strip_names(&[0, 97, 115, 109, 1, 0, 0, 0, 1, 127]).is_err());
}

#[test]
fn ui_input_sort_normalizes_windows_separators() {
    let fixture = tempfile::tempdir().expect("fixture");
    let root = fixture.path();
    fs::create_dir_all(root.join("leptos/build")).expect("directories");
    fs::write(root.join("leptos/index.html"), "page").expect("page");
    fs::write(root.join("leptos/build/input.txt"), "build").expect("build");
    let expected = json!({
        "sha256": build::sha(b"leptos/build/input.txt\0build\0leptos/index.html\0page\0"),
        "files": 2
    });
    for folder in ["leptos/build", "leptos\\build"] {
        assert_eq!(
            ui::fingerprint_inputs(root, &["leptos/index.html".into(), folder.into()])
                .expect("fingerprint"),
            expected
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn build_lock_releases_after_the_existing_flock_owner_dies() {
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
        time::Duration,
    };
    let fixture = tempfile::tempdir().expect("fixture");
    let lock = fixture.path().join("ui-build.lock");
    let mut child = Command::new("flock")
        .arg("--no-fork")
        .arg(&lock)
        .args(["sh", "-c", "printf 'ready\\n'; read -r line"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("old builder lock");
    let mut ready = String::new();
    BufReader::new(child.stdout.take().expect("child stdout"))
        .read_line(&mut ready)
        .expect("lock notification");
    if ready != "ready\n" {
        let _ = child.kill();
        let _ = child.wait();
        panic!("old builder did not acquire the lock");
    }
    let refused = ui::with_build_lock(&lock, Duration::ZERO, || Ok(()));
    child.kill().expect("stop old builder");
    child.wait().expect("reap old builder");
    assert!(
        refused
            .expect_err("live flock owner")
            .to_string()
            .contains("lane busy")
    );
    ui::with_build_lock(&lock, Duration::ZERO, || Ok(())).expect("released on owner death");
}

#[cfg(target_os = "linux")]
#[test]
fn fallback_lock_detects_a_reused_pid() {
    let now = 7;
    let fixture = tempfile::tempdir().expect("fixture");
    let lock = fixture.path().join("ui-build.lock");
    let owner = ui::try_owner_file(&lock, now)
        .expect("lock")
        .expect("owner");
    let mut record = build::read_json(&lock).expect("owner record");
    assert!(!ui::owner_is_stale(&fs::read(&lock).expect("lock"), now));
    record["startTicks"] = json!("different-process");
    let reused = serde_json::to_vec(&record).expect("record");
    assert!(ui::owner_is_stale(&reused, now));
    fs::write(&lock, &reused).expect("reused PID");
    drop(owner);
    assert_eq!(fs::read(&lock).expect("new record"), reused);
    ui::try_owner_file(&lock, now)
        .expect("lock")
        .expect("reclaimed");
}
#[test]
fn dashboard_aliases_and_package_metadata_are_staged() {
    let fixture = tempfile::tempdir().expect("fixture");
    let artifacts = fixture.path().join("artifacts");
    let package = fixture.path().join("package");
    fs::create_dir_all(&artifacts).expect("artifacts");
    let ext = if cfg!(windows) { ".exe" } else { "" };
    for stem in ["aac-http", "ccs"] {
        fs::write(artifacts.join(format!("{stem}{ext}")), stem).expect("binary");
    }
    let rust = package.join("dist/native");
    build::stage_dashboard(&rust, &artifacts).expect("stage");
    let mut files = fs::read_dir(&rust)
        .expect("files")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    files.sort();
    let rows = files
        .iter()
        .map(|n| json!([n, fs::read_to_string(rust.join(n)).expect("bytes")]))
        .collect::<Vec<_>>();
    let expected_files = [
        "aac-http",
        "ai-account-center",
        "ccs",
        "ccs-codex",
        "ccs-droid",
        "ccsd",
        "ccsx",
        "ccsxp",
    ]
    .into_iter()
    .map(|name| {
        json!([
            format!("{name}{ext}"),
            if name == "aac-http" {
                "aac-http"
            } else {
                "ccs"
            },
        ])
    })
    .collect::<Vec<_>>();
    assert_eq!(json!(rows), json!(expected_files));
    build::write_json(
        &package.join("package.json"),
        &json!({"name":"fixture","bin":{}}),
    )
    .expect("package");
    build::stage_manifest(&package).expect("metadata");
    let actual = build::read_json(&package.join("package.json")).expect("read");
    let bins = [
        "ai-account-center",
        "ccs",
        "ccs-droid",
        "ccsd",
        "ccs-codex",
        "ccsx",
        "ccsxp",
    ]
    .into_iter()
    .map(|name| (name.to_string(), json!(format!("dist/native/{name}{ext}"))))
    .collect::<serde_json::Map<_, _>>();
    assert_eq!(actual, json!({"name":"fixture","bin":bins}));
    fs::create_dir(package.join(".git")).expect("git");
    assert!(build::stage_manifest(&package).is_err());
}

#[cfg(unix)]
fn dashboard_command_fixture(prebuilt: bool) -> tempfile::TempDir {
    let fixture = tempfile::tempdir().expect("fixture");
    let root = fixture.path();
    fs::write(root.join("Cargo.toml"), "[workspace]\n").expect("workspace marker");
    fs::create_dir_all(root.join("config/tables")).expect("config directory");
    fs::write(root.join("config/tables/providers.json"), "{}").expect("provider marker");
    fs::create_dir(root.join("bin")).expect("fake runner directory");
    let cargo = root.join("bin/cargo");
    fs::write(
        &cargo,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" \"$CARGO_PROFILE_RELEASE_LTO/$CARGO_PROFILE_RELEASE_CODEGEN_UNITS\" > cargo.log\n",
    )
    .expect("fake Cargo");
    build::mode(&cargo, 0o755).expect("executable fake Cargo");
    if prebuilt {
        let release = root.join("target/release");
        fs::create_dir_all(&release).expect("release directory");
        fs::write(release.join("aac-http"), "server").expect("fake server");
        fs::write(release.join("ccs"), "launcher").expect("fake launcher");
    }
    fixture
}

#[cfg(unix)]
fn run_dashboard_command(root: &std::path::Path, skip_build: bool) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_aac-xtask"));
    command
        .args(["build", "dashboard"])
        .current_dir(root)
        .env("PATH", root.join("bin"))
        .env("CARGO_TARGET_DIR", "target")
        .env("CARGO_BUILD_JOBS", "3")
        .env_remove("CARGO_PROFILE_RELEASE_LTO")
        .env_remove("CARGO_PROFILE_RELEASE_CODEGEN_UNITS")
        .env_remove("AAC_NO_LOCAL_RUST_BUILD");
    if skip_build {
        command.env("AAC_NO_LOCAL_RUST_BUILD", "1");
    }
    let out = command.output().expect("dashboard command");
    assert!(
        out.status.success(),
        "dashboard command: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

#[cfg(unix)]
#[test]
fn dashboard_opt_out_skips_cargo_and_staging_without_artifacts() {
    let fixture = dashboard_command_fixture(false);
    let root = fixture.path();
    let out = run_dashboard_command(root, true);
    assert!(String::from_utf8_lossy(&out.stderr).contains("AAC_NO_LOCAL_RUST_BUILD=1"));
    assert!(!root.join("cargo.log").exists());
    assert!(!root.join("dist/native").exists());
}

#[cfg(unix)]
#[test]
fn dashboard_opt_out_stages_prebuilt_artifacts_without_cargo() {
    let fixture = dashboard_command_fixture(true);
    let root = fixture.path();
    run_dashboard_command(root, true);
    assert!(!root.join("cargo.log").exists());
    for (name, bytes) in [
        ("aac-http", "server"),
        ("ai-account-center", "launcher"),
        ("ccs", "launcher"),
    ] {
        assert_eq!(
            fs::read_to_string(root.join("dist/native").join(name)).expect("staged binary"),
            bytes
        );
    }
}

#[cfg(unix)]
#[test]
fn dashboard_build_calls_locked_release_cargo_with_thin_lto() {
    let fixture = dashboard_command_fixture(true);
    let root = fixture.path();
    run_dashboard_command(root, false);
    let cargo_log = fs::read_to_string(root.join("cargo.log")).expect("fake Cargo ran");
    assert_eq!(
        cargo_log.lines().collect::<Vec<_>>(),
        [
            "build",
            "--release",
            "--locked",
            "-j",
            "3",
            "-p",
            "aac-http",
            "--bin",
            "aac-http",
            "--bin",
            "ccs",
            "thin/16"
        ]
    );
    assert!(root.join("dist/native/ai-account-center").is_file());
}
