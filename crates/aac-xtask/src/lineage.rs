//! Deployment ancestry and private installation storage.
use crate::build::Result;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
const OVERRIDE: &str = aac_files::install_gate::OVERRIDE;
/// The install gate this module's operations read and write, re-exported for the release tool.
pub use aac_files::install_gate::{
    build_problem, check, commit, initialize, parse_build, parse_ledger, running_problem,
    source_checkout, verdict,
};
fn branch(v: &Value) -> Value {
    v.as_str()
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 128
                && s.as_bytes()[0].is_ascii_alphanumeric()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b))
        })
        .map_or(Value::Null, |s| json!(s))
}
fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).to_string())
}
/// Read checkout lineage and refresh the main reference when necessary.
pub fn read_source(root: &Path) -> Option<Value> {
    let top = git(root, &["rev-parse", "--show-toplevel"])?;
    if fs::canonicalize(top.trim()).ok()? != fs::canonicalize(root).ok()? {
        return None;
    }
    let sha = git(root, &["rev-parse", "HEAD"])?.trim().to_owned();
    let rows: Vec<String> = git(root, &["rev-list", "--max-count=100000", "HEAD"])?
        .lines()
        .filter(|s| commit(s))
        .map(str::to_owned)
        .collect();
    if !commit(&sha) || rows.first() != Some(&sha) {
        return None;
    }
    let dirty = git(
        root,
        &[
            "status",
            "--porcelain",
            "--untracked-files=normal",
            "--",
            "scripts",
            "lib",
            "config",
            "crates",
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
            "web-dashboard",
            "browser-bridge",
            "macos-bar",
            "windows-bar",
            "package.json",
            "bun.lock",
        ],
    )?;
    let name = git(root, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    let name = name.trim();
    let ancestor = || {
        git(
            root,
            &[
                "merge-base",
                "--is-ancestor",
                &sha,
                "refs/remotes/origin/main",
            ],
        )
        .is_some()
    };
    let mut main = ancestor();
    if !main {
        git(
            root,
            &[
                "fetch",
                "--quiet",
                "origin",
                "+refs/heads/main:refs/remotes/origin/main",
            ],
        );
        main = ancestor();
    }
    Some(
        json!({"version":1,"commit":sha,"branch":if name=="HEAD" {Value::Null} else {branch(&json!(name))},"dirty":!dirty.trim().is_empty(),"onMain":main,"shallow":git(root,&["rev-parse","--is-shallow-repository"] )?.trim()=="true","builtAt":chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis,true),"lineage":rows}),
    )
}
/// Write build metadata into the destination directory.
pub fn record(root: &Path, out: &Path) -> Result<Value> {
    let v=read_source(root).unwrap_or_else(||json!({"version":1,"commit":null,"branch":null,"dirty":null,"onMain":null,"builtAt":chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis,true),"lineage":[]}));
    fs::create_dir_all(out)?;
    fs::write(out.join("build-info.json"), format!("{v}\n"))?;
    Ok(v)
}
fn describe(v: &Value) -> String {
    let sha = v["commit"].as_str().unwrap_or("");
    let short = &sha[..sha.len().min(8)];
    v["branch"]
        .as_str()
        .map_or_else(|| short.to_owned(), |b| format!("{short} ({b})"))
}
/// Resolve compatible account storage environment settings.
pub fn ccs_dir() -> Result<PathBuf> {
    let cwd = std::env::current_dir()?;
    if let Some(v) = std::env::var_os("CCS_DIR").filter(|v| !v.is_empty()) {
        return Ok(cwd.join(v));
    }
    let home = std::env::var_os("CCS_HOME")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }))
        .ok_or("Cannot locate home directory")?;
    Ok(cwd.join(home).join(".ccs"))
}
/// Require the exact clean landed release checkout.
pub fn require_landed(root: &Path, v: &Value, expected: &str) -> Result<()> {
    if !commit(expected) || v["commit"] != expected {
        return Err("Check out the exact landed release commit".into());
    }
    if v["shallow"] != false {
        return Err("Use a full source checkout for deployment lineage".into());
    }
    if v["onMain"] != true {
        return Err("Wait for origin/main to contain the release before staging".into());
    }
    if v["dirty"] != false
        || git(root, &["status", "--porcelain", "--untracked-files=normal"])
            .is_none_or(|s| !s.trim().is_empty())
    {
        return Err("Use a clean landed release checkout".into());
    }
    Ok(())
}
/// Print a lineage result and preserve its exit status.
pub fn print_verdict(v: Value) -> Result<()> {
    if let Some(s) = v["message"].as_str() {
        if v["ok"] == true {
            println!("[!] {s}");
        } else {
            eprintln!("[X] {s}");
        }
    }
    if v["ok"] == true {
        Ok(())
    } else {
        Err(Box::new(crate::SilentExit(1)))
    }
}
/// Dispatch this module’s command line operations.
pub fn run(root: &Path, args: &[String]) -> Result<()> {
    match args.first().map(String::as_str) {
        Some("record-build") => {
            let v = record(root, &root.join("dist"))?;
            if v["commit"].is_string() {
                println!(
                    "[OK] Build lineage: {}, {} commits{}{}",
                    describe(&v),
                    v["lineage"].as_array().map_or(0, Vec::len),
                    if v["onMain"] == true {
                        ", on origin/main"
                    } else {
                        ", NOT on origin/main (installation will refuse it)"
                    },
                    if v["dirty"] == true {
                        ", with uncommitted changes (installation will refuse it)"
                    } else {
                        ""
                    }
                );
            } else {
                println!(
                    "[!] Build lineage: not a git checkout; installation cannot verify this build."
                );
            }
            Ok(())
        }
        Some("preflight") => print_verdict(verdict(
            read_source(root).map_or_else(
                || Some("The checkout commits could not be read with git.".into()),
                |v| build_problem(&v),
            ),
            std::env::var(OVERRIDE).as_deref() == Ok("1"),
        )),
        Some("check") => print_verdict(check(
            root,
            &ccs_dir()?,
            std::env::var(OVERRIDE).as_deref() == Ok("1"),
        )),
        _ => Err("Usage: aac-xtask release lineage record-build|preflight|check".into()),
    }
}
