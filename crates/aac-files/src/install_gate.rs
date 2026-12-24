//! The package install gate: what npm and bun run as `postinstall` for an installed package.
//!
//! A build records every commit it contains in `dist/build-info.json` and whether its commit is
//! on origin/main; the installed dashboard records the build it runs in
//! `<CCS dir>/deployed-build.json`. Installation refuses a package that is not on origin/main,
//! has uncommitted changes, or does not contain that running build. A failed postinstall makes
//! npm keep the previous installation. [`OVERRIDE`] permits an intentional rollback.
//!
//! The same functions answer `aac-xtask release lineage` (build tooling) and
//! `ai-account-center --postinstall` (the shipped package), so the refusal text has one source.

use crate::read::{self, Read, ReadPolicy};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The emergency-rollback switch every installer reads.
pub const OVERRIDE: &str = "AAC_ALLOW_DEPLOY_REGRESSION";
/// The running-build record the dashboard writes and installers read.
pub const LEDGER: &str = "deployed-build.json";
/// Current CLI name and retained migration command names, in metadata order.
pub const COMMANDS: &[&str] = &[
    "ai-account-center",
    "ccs",
    "ccs-droid",
    "ccsd",
    "ccs-codex",
    "ccsx",
    "ccsxp",
];
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;

/// Whether a string is a full lowercase Git commit identifier.
pub fn commit(s: &str) -> bool {
    s.len() == 40
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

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

/// Validate and normalize recorded build metadata; `None` for a record that proves nothing.
pub fn parse_build(v: &Value) -> Option<Value> {
    if v["version"] != 1 {
        return None;
    }
    if v["commit"].is_null() && v.get("commit").is_some() {
        return Some(json!({"commit":null,"branch":null,"dirty":null,"onMain":null,"lineage":[]}));
    }
    let c = v["commit"].as_str()?;
    let rows = v["lineage"].as_array()?;
    if !commit(c)
        || !v["dirty"].is_boolean()
        || rows.first() != Some(&v["commit"])
        || !rows.iter().all(|c| c.as_str().is_some_and(commit))
    {
        return None;
    }
    Some(
        json!({"commit":c,"branch":branch(&v["branch"]),"dirty":v["dirty"],"onMain":v["onMain"]==true,"shallow":v["shallow"]==true,"lineage":rows}),
    )
}

/// Validate the running dashboard deployment record.
pub fn parse_ledger(v: &Value) -> Option<Value> {
    (v["version"] == 1 && v["commit"].as_str().is_some_and(commit)).then(
        || json!({"commit":v["commit"],"branch":branch(&v["branch"]),"dirty":v["dirty"]==true}),
    )
}

fn describe(v: &Value) -> String {
    let sha = v["commit"].as_str().unwrap_or("");
    let short = &sha[..sha.len().min(8)];
    v["branch"]
        .as_str()
        .map_or_else(|| short.to_owned(), |b| format!("{short} ({b})"))
}

/// Explain why a build cannot be installed.
pub fn build_problem(v: &Value) -> Option<String> {
    if v["commit"].as_str().is_none() {
        return Some("This package does not record the commit it was built from, so it cannot be shown to be a committed build of origin/main. Build it from a git checkout of main.".into());
    }
    if v["dirty"] == true {
        return Some(format!(
            "This package was built from {} with uncommitted changes. A later build could not keep them. Commit, merge into main and rebuild.",
            describe(v)
        ));
    }
    if v["onMain"] != true {
        return Some(format!(
            "This package was built from {}, which is not on origin/main. A fix installed before it is merged is removed by the next build of main. Merge it into main, push, then rebuild and install.",
            describe(v)
        ));
    }
    None
}

/// Explain whether installation would discard a deployed fix.
pub fn running_problem(v: &Value, ledger: &Value) -> Option<String> {
    if ledger.is_null() {
        return None;
    }
    let running = describe(ledger);
    if ledger["dirty"] == true {
        return Some(format!(
            "The dashboard on this computer runs {running} with uncommitted changes, which this package cannot prove it keeps."
        ));
    }
    if !v["lineage"]
        .as_array()
        .is_some_and(|a| a.contains(&ledger["commit"]))
    {
        let c = ledger["commit"].as_str().unwrap_or("");
        let b = ledger["branch"].as_str().unwrap_or(&c[..c.len().min(8)]);
        return Some(format!(
            "This package ({}) does not contain {running}, which the dashboard on this computer runs. Installing it would remove deployed fixes. Merge {b} into main, rebuild from main and install that package.{}",
            describe(v),
            if v["shallow"] == true {
                " It was built from a shallow clone with incomplete history; build from a full clone."
            } else {
                ""
            }
        ));
    }
    None
}

/// Apply the explicit emergency rollback override to a refusal.
pub fn verdict(problem: Option<String>, override_allowed: bool) -> Value {
    match problem {
        None => json!({"ok":true,"message":null}),
        Some(p) if override_allowed => {
            json!({"ok":true,"message":format!("{p} Installing anyway because {OVERRIDE}=1.")})
        }
        Some(p) => {
            json!({"ok":false,"message":format!("{p} Only for an intentional rollback or emergency, set {OVERRIDE}=1.")})
        }
    }
}

fn bounded_json(path: &Path) -> Value {
    match read::read(path, &ReadPolicy::capped(MAX_FILE_BYTES)) {
        Read::Bytes(bytes, _) => serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        _ => Value::Null,
    }
}

/// Check a package against the running-build ledger; `ccs_dir` holds [`LEDGER`].
pub fn check(package_root: &Path, ccs_dir: &Path, override_allowed: bool) -> Value {
    let v = parse_build(&bounded_json(&package_root.join("dist/build-info.json")))
        .unwrap_or(Value::Null);
    let file = ccs_dir.join(LEDGER);
    let ledger = parse_ledger(&bounded_json(&file));
    let unreadable = match fs::symlink_metadata(&file) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        _ => ledger.is_none(),
    };
    verdict(
        build_problem(&v)
            .or_else(|| {
                unreadable.then(|| {
                    format!(
                        "The running build record {} cannot be read, so this package cannot be checked against it. Restart the dashboard to rewrite it.",
                        file.display()
                    )
                })
            })
            .or_else(|| running_problem(&v, &ledger.unwrap_or(Value::Null))),
        override_allowed,
    )
}

/// Whether this package is a git checkout (which runs its own build).
pub fn source_checkout(package_root: &Path) -> bool {
    package_root.join(".git").exists() || package_root.join("src/ccs.ts").exists()
}

/// Create private storage while preserving existing files, permissions and symlinks.
pub fn initialize(dir: &Path) -> io::Result<()> {
    match fs::metadata(dir) {
        Ok(m) if m.is_dir() => return Ok(()),
        Ok(_) => return Err(invalid("Account configuration path is not a directory.")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    if fs::symlink_metadata(dir).is_ok() {
        return Err(invalid("Account configuration path is unavailable."));
    }
    let mut b = fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.create(dir)
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

/// `os.homedir`: HOME, then USERPROFILE.
pub fn home() -> Option<PathBuf> {
    std::env::home_dir()
}

/// `pwd.getpwnam(name).pw_dir`, or `pwd.getpwuid(os.getuid()).pw_dir` when no name is given.
#[cfg(unix)]
#[allow(unsafe_code)]
pub fn home_in_passwd(user: Option<&str>) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let name = match user {
        Some(user) => Some(std::ffi::CString::new(user).ok()?),
        None => None,
    };
    let mut buffer = vec![0u8; 4096];
    loop {
        let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
        let mut found: *mut libc::passwd = std::ptr::null_mut();
        let capacity = buffer.len();
        let code = match &name {
            Some(name) => unsafe {
                libc::getpwnam_r(
                    name.as_ptr(),
                    &mut entry,
                    buffer.as_mut_ptr().cast(),
                    capacity,
                    &mut found,
                )
            },
            None => unsafe {
                libc::getpwuid_r(
                    libc::getuid(),
                    &mut entry,
                    buffer.as_mut_ptr().cast(),
                    capacity,
                    &mut found,
                )
            },
        };
        if code == libc::ERANGE && capacity < 1 << 20 {
            buffer.resize(capacity * 2, 0);
            continue;
        }
        if code != 0 || found.is_null() || entry.pw_dir.is_null() {
            return None;
        }
        let dir = unsafe { std::ffi::CStr::from_ptr(entry.pw_dir) };
        return Some(PathBuf::from(std::ffi::OsStr::from_bytes(dir.to_bytes())));
    }
}

/// `CCS_DIR`, else `<CCS_HOME|home>/.ccs`, resolved against the working directory.
pub fn ccs_dir_from(env: impl Fn(&str) -> Option<OsString>) -> io::Result<PathBuf> {
    let cwd = std::env::current_dir()?;
    let resolve = |selected: PathBuf| {
        #[cfg(windows)]
        let selected = if !selected.has_root()
            && matches!(
                selected.components().next(),
                Some(std::path::Component::Prefix(_))
            ) {
            std::path::absolute(&selected)?
        } else {
            selected
        };
        crate::path::node::resolve(&cwd, &selected).map_err(io::Error::other)
    };
    if let Some(dir) = env("CCS_DIR").filter(|v| !v.is_empty()) {
        return resolve(dir.into());
    }
    let base = env("CCS_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(home)
        .ok_or_else(|| invalid("Cannot locate home directory"))?;
    Ok(resolve(base)?.join(".ccs"))
}

/// Validate installed command metadata and required payloads; `suffix` is `.exe` on Windows.
pub fn installed_dashboard(package_root: &Path, suffix: &str) -> io::Result<()> {
    if source_checkout(package_root) {
        return Ok(());
    }
    let manifest = bounded_json(&package_root.join("package.json"));
    let bins = manifest["bin"]
        .as_object()
        .ok_or_else(|| invalid("Dashboard command metadata is invalid for this platform"))?;
    for name in COMMANDS {
        if bins.get(*name).and_then(Value::as_str) != Some(&format!("dist/native/{name}{suffix}")) {
            return Err(invalid(&format!(
                "Dashboard command metadata is invalid for this platform: {name}"
            )));
        }
    }
    let mut paths = bins
        .values()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect::<Vec<_>>();
    paths.extend([
        format!("dist/native/aac-http{suffix}"),
        "dist/ui/app/index.html".into(),
    ]);
    for p in paths {
        let file = fs::metadata(package_root.join(&p))?;
        if !file.is_file() || file.len() == 0 {
            return Err(invalid(&format!("Incomplete dashboard package: {p}")));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn package(root: &Path, info: Value) {
        fs::create_dir_all(root.join("dist")).expect("dist");
        fs::write(root.join("dist/build-info.json"), info.to_string()).expect("info");
    }

    fn ledger(dir: &Path, value: Value) {
        fs::create_dir_all(dir).expect("dir");
        fs::write(dir.join(LEDGER), value.to_string()).expect("ledger");
    }

    #[cfg(windows)]
    #[test]
    fn installer_resolves_windows_storage_path_forms() {
        let cwd = std::env::current_dir().expect("working directory");
        let drive_cwd = std::path::absolute("C:.").expect("drive working directory");
        for (selected, expected) in [
            (r"missing\..\storage", cwd.join("storage")),
            (r"C:missing\..\storage", drive_cwd.join("storage")),
            (
                r"\missing\..\storage",
                cwd.ancestors().last().expect("drive root").join("storage"),
            ),
            (r"C:\missing\..\storage", PathBuf::from(r"C:\storage")),
            (
                r"\\server\share\missing\..\storage",
                PathBuf::from(r"\\server\share\storage"),
            ),
        ] {
            assert_eq!(
                ccs_dir_from(|key| (key == "CCS_DIR").then(|| selected.into()))
                    .expect("resolved installer path"),
                expected,
                "{selected}"
            );
        }
    }

    #[test]
    fn a_build_that_proves_nothing_is_refused_with_the_install_instruction() {
        assert_eq!(
            build_problem(&Value::Null).expect("problem"),
            "This package does not record the commit it was built from, so it cannot be shown to be a committed build of origin/main. Build it from a git checkout of main."
        );
        assert_eq!(
            build_problem(
                &json!({"commit":A,"branch":"topic/x","dirty":true,"onMain":true,"lineage":[A]})
            )
            .expect("problem"),
            format!(
                "This package was built from {} (topic/x) with uncommitted changes. A later build could not keep them. Commit, merge into main and rebuild.",
                &A[..8]
            )
        );
        assert_eq!(
            build_problem(
                &json!({"commit":A,"branch":Value::Null,"dirty":false,"onMain":false,"lineage":[A]})
            )
            .expect("problem"),
            format!(
                "This package was built from {}, which is not on origin/main. A fix installed before it is merged is removed by the next build of main. Merge it into main, push, then rebuild and install.",
                &A[..8]
            )
        );
        assert_eq!(
            build_problem(&json!({"commit":A,"dirty":false,"onMain":true,"lineage":[A]})),
            None
        );
    }

    #[test]
    fn a_running_build_the_package_lacks_is_refused() {
        let built = json!({"commit":A,"branch":"main","dirty":false,"onMain":true,"shallow":true,"lineage":[A]});
        let running = json!({"commit":B,"branch":"fix/retained","dirty":false});
        assert_eq!(
            running_problem(&built, &running).expect("problem"),
            format!(
                "This package ({} (main)) does not contain {} (fix/retained), which the dashboard on this computer runs. Installing it would remove deployed fixes. Merge fix/retained into main, rebuild from main and install that package. It was built from a shallow clone with incomplete history; build from a full clone.",
                &A[..8],
                &B[..8]
            )
        );
        assert_eq!(
            running_problem(&built, &json!({"commit":B,"dirty":true})).expect("problem"),
            format!(
                "The dashboard on this computer runs {} with uncommitted changes, which this package cannot prove it keeps.",
                &B[..8]
            )
        );
        assert_eq!(running_problem(&built, &Value::Null), None);
    }

    #[test]
    fn the_override_turns_a_refusal_into_a_notice() {
        let problem = || Some("Refused.".to_owned());
        assert_eq!(
            verdict(problem(), false),
            json!({"ok":false,"message":format!("Refused. Only for an intentional rollback or emergency, set {OVERRIDE}=1.")})
        );
        assert_eq!(
            verdict(problem(), true),
            json!({"ok":true,"message":format!("Refused. Installing anyway because {OVERRIDE}=1.")})
        );
        assert_eq!(verdict(None, false), json!({"ok":true,"message":null}));
    }

    #[test]
    fn a_fresh_install_and_a_retained_build_are_both_accepted() {
        let scope = tempdir().expect("scope");
        let root = scope.path().join("package");
        let ccs = scope.path().join("ccs");
        package(
            &root,
            json!({"version":1,"commit":A,"branch":"main","dirty":false,"onMain":true,"lineage":[A,B]}),
        );
        assert_eq!(check(&root, &ccs, false), json!({"ok":true,"message":null}));
        ledger(
            &ccs,
            json!({"version":1,"commit":B,"branch":"fix/retained","dirty":false}),
        );
        assert_eq!(check(&root, &ccs, false), json!({"ok":true,"message":null}));
    }

    #[test]
    fn an_unreadable_ledger_names_the_record_and_a_missing_build_is_refused() {
        let scope = tempdir().expect("scope");
        let root = scope.path().join("package");
        let ccs = scope.path().join("ccs");
        fs::create_dir_all(&ccs).expect("ccs");
        fs::write(ccs.join(LEDGER), b"{not json").expect("ledger");
        let record = ccs.join(LEDGER);
        assert_eq!(
            check(&root, &ccs, false),
            json!({"ok":false,"message":format!("This package does not record the commit it was built from, so it cannot be shown to be a committed build of origin/main. Build it from a git checkout of main. Only for an intentional rollback or emergency, set {OVERRIDE}=1.")})
        );
        package(
            &root,
            json!({"version":1,"commit":A,"branch":"main","dirty":false,"onMain":true,"lineage":[A]}),
        );
        assert_eq!(
            check(&root, &ccs, false),
            json!({"ok":false,"message":format!("The running build record {} cannot be read, so this package cannot be checked against it. Restart the dashboard to rewrite it. Only for an intentional rollback or emergency, set {OVERRIDE}=1.", record.display())})
        );
    }

    #[test]
    fn storage_creation_is_private_and_never_replaces_what_is_there() {
        let scope = tempdir().expect("scope");
        let dir = scope.path().join("storage");
        initialize(&dir).expect("create");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&dir).expect("metadata").permissions().mode() & 0o777,
                0o700
            );
        }
        fs::write(dir.join("keep"), "existing").expect("keep");
        initialize(&dir).expect("preserve");
        assert_eq!(
            fs::read_to_string(dir.join("keep")).expect("keep"),
            "existing"
        );

        let file = scope.path().join("file");
        fs::write(&file, "preserved").expect("file");
        assert_eq!(
            initialize(&file).expect_err("file").to_string(),
            "Account configuration path is not a directory."
        );

        #[cfg(unix)]
        {
            let link = scope.path().join("link");
            std::os::unix::fs::symlink(scope.path().join("missing"), &link).expect("link");
            assert_eq!(
                initialize(&link).expect_err("link").to_string(),
                "Account configuration path is unavailable."
            );
            assert!(fs::symlink_metadata(&link).expect("link").is_symlink());
            assert!(!scope.path().join("missing").exists());
        }
    }

    #[test]
    fn the_installed_package_must_declare_and_carry_every_command() {
        let scope = tempdir().expect("scope");
        let root = scope.path().join("package");
        let bins = COMMANDS
            .iter()
            .map(|name| ((*name).to_owned(), json!(format!("dist/native/{name}"))))
            .collect::<serde_json::Map<String, Value>>();
        let manifest = |bins: &serde_json::Map<String, Value>| {
            fs::write(
                root.join("package.json"),
                json!({"bin":Value::Object(bins.clone())}).to_string(),
            )
            .expect("manifest");
        };
        fs::create_dir_all(root.join("dist/native")).expect("native");
        fs::create_dir_all(root.join("dist/ui/app")).expect("ui");
        manifest(&bins);
        for name in ["aac-http", "ai-account-center"] {
            let file = root.join(format!("dist/native/{name}"));
            fs::write(&file, b"binary").expect("command");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).expect("mode");
            }
        }
        for name in COMMANDS.iter().filter(|n| **n != "ai-account-center") {
            fs::copy(
                root.join("dist/native/ai-account-center"),
                root.join(format!("dist/native/{name}")),
            )
            .expect("command");
        }
        fs::write(root.join("dist/ui/app/index.html"), b"<html></html>").expect("page");
        installed_dashboard(&root, "").expect("complete package");

        let mut wrong = bins.clone();
        wrong.insert("ccs".into(), "dist/native/elsewhere".into());
        manifest(&wrong);
        assert_eq!(
            installed_dashboard(&root, "")
                .expect_err("package")
                .to_string(),
            "Dashboard command metadata is invalid for this platform: ccs"
        );

        manifest(&bins);
        fs::write(root.join("dist/ui/app/index.html"), b"").expect("empty");
        assert_eq!(
            installed_dashboard(&root, "")
                .expect_err("package")
                .to_string(),
            "Incomplete dashboard package: dist/ui/app/index.html"
        );
    }
}
