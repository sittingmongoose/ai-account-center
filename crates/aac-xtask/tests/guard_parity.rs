//! The JS and Rust personal-detail guards must agree (lead, release 65 assembly).
//!
//! `scripts/personal-detail-guard.js` stays for the VM pre-push, where Rust
//! cannot be built; `aac-xtask check personal` covers the landing gate and
//! Push CI. Both read copies of the same hashed policy, so this test runs
//! both on the same fixture sets and requires the same verdicts: the real
//! tree (its allowlisted files included) must pass both, and an
//! unallowlisted file carrying a blocked detail must fail both.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

/// JS guard verdict: true when `node scripts/personal-detail-guard.js` passes.
fn js_passes(repo: &Path, root: &Path) -> (bool, String) {
    let out = Command::new("node")
        .arg(repo.join("scripts/personal-detail-guard.js"))
        .arg("--root")
        .arg(root)
        .output()
        .expect("run the JS personal-detail guard (node required)");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), text)
}

fn git(root: &Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .status()
        .expect("run git for the guard fixture");
    assert!(status.success(), "git {args:?} in {}", root.display());
}

#[test]
fn js_and_rust_personal_guards_agree() {
    let repo = repo_root();

    // Allowlisted set: the real tree, whose allowlisted product files keep
    // their pinned values on purpose. Both guards must pass it.
    let rust_problems = aac_xtask::guards::personal(&repo).expect("rust guard on the tree");
    assert!(
        rust_problems.is_empty(),
        "rust guard must pass the tree: {rust_problems:?}"
    );
    let (js_ok, js_text) = js_passes(&repo, &repo);
    assert!(js_ok, "JS guard must pass the tree:\n{js_text}");

    // Unallowlisted detail: an allowlisted file's bytes at a path the
    // allowlist does not excuse. Both guards must fail and name the file.
    // (The bytes are copied from tracked product code into scratch only;
    // no blocked value is written in plain text here.)
    let tmp = tempfile::tempdir().expect("guard fixture dir");
    let fixture = tmp.path();
    fs::create_dir_all(fixture.join("src")).expect("fixture src");
    let detail = fs::read(repo.join("crates/aac-agent/src/history.rs")).expect("read allowlisted");
    fs::write(fixture.join("src/copy.rs"), &detail).expect("write unallowlisted copy");
    git(fixture, &["init", "-q"]);
    git(fixture, &["add", "src/copy.rs"]);

    let rust_problems = aac_xtask::guards::personal(fixture).expect("rust guard on the fixture");
    assert!(
        rust_problems
            .iter()
            .any(|p| p["file"].as_str() == Some("src/copy.rs")),
        "rust guard must refuse the unallowlisted detail: {rust_problems:?}"
    );
    let (js_ok, js_text) = js_passes(&repo, fixture);
    assert!(
        !js_ok && js_text.contains("src/copy.rs"),
        "JS guard must refuse the unallowlisted detail:\n{js_text}"
    );
}
