use super::*;
use std::cmp::Reverse;

const MANAGED_AGY: &str = ".local/share/ai-account-center/antigravity-runtime/bin/agy";
const CODEX_PACKAGE: &str = "@openai/codex";

pub(super) async fn detect(host: &Host, probe: &impl Probe, name: &str) -> Option<Install> {
    let home = &host.home;
    let managed_root = match name {
        "codex" => Some(home.join(".codex/packages/standalone/releases")),
        "claude" => Some(home.join(".local/share/claude/versions")),
        _ => None,
    };
    let located = host.which(name).filter(|path| {
        name != "agy" || host.platform != Platform::Ubuntu || *path != home.join(MANAGED_AGY)
    });
    let mut candidates: Vec<PathBuf> = located.into_iter().collect();
    if host.platform == Platform::Windows {
        let exe = format!("{name}.exe");
        let local_name = host.local.join(name);
        let program = host.local.join("Programs").join(name);
        candidates.extend([
            home.join(".local/bin").join(&exe),
            local_name.join("bin").join(&exe),
            local_name.join(&exe),
            program.join(&exe),
            program.join(format!("{name}.ps1")),
            program.join(format!("{name}.cmd")),
            host.roaming.join("npm").join(format!("{name}.cmd")),
        ]);
    } else {
        if managed_root.is_some() {
            candidates.splice(
                0..0,
                host.path
                    .iter()
                    .filter(|path| path.is_absolute())
                    .map(|path| path.join(name)),
            );
        }
        candidates.extend([
            home.join(".local/bin").join(name),
            home.join(".bun/bin").join(name),
            host.system("/opt/homebrew/bin").join(name),
            host.system("/usr/local/bin").join(name),
        ]);
    }
    let found: Vec<_> = unique(candidates)
        .into_iter()
        .filter(|path| path.is_file())
        .collect();
    let managed = managed_root
        .filter(|_| host.platform != Platform::Windows)
        .and_then(|root| {
            let root = real(&root);
            found.iter().find(|path| real(path).starts_with(&root))
        });
    let path = managed.or_else(|| found.first())?;
    if host.platform == Platform::Windows {
        if name == "muse" {
            return Some(windows_muse(host, probe, path).await);
        }
        if extension(path) == "cmd" {
            return Some(if name == "codex" {
                Install::new(
                    "npm",
                    package_version(&path.parent()?.join("node_modules/@openai/codex")),
                )
            } else {
                Install::new("unsupported", None)
            });
        }
        if matches!(extension(path).as_str(), "bat" | "ps1") {
            return Some(Install::new("native", None));
        }
    }
    let Some(current) = probe.version(path).await else {
        return Some(Install::new("native", None));
    };
    let manager = if name == "codex"
        && host.platform != Platform::Windows
        && managed.is_none()
        && let Some(bin) = path
            .parent()
            .filter(|folder| folder.file_name() == Some(OsStr::new("bin")))
        && let Some(prefix) = bin.parent()
        && let root = prefix.join("lib/node_modules/@openai/codex")
        && real(path).starts_with(real(&root))
        && is_codex_package(&root)
    {
        "npm"
    } else {
        "native"
    };
    let mut install = Install::new(manager, Some(current));
    if let Some(managed) = managed {
        install.strays = strays(host, probe, found.iter(), managed).await;
    }
    Some(install)
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(OsStr::to_str)
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn codex_package(root: &Path) -> Option<Value> {
    read_json(&root.join("package.json"), 65_536).filter(|info| info["name"] == CODEX_PACKAGE)
}

fn is_codex_package(root: &Path) -> bool {
    codex_package(root).is_some()
}

fn package_version(root: &Path) -> Option<String> {
    version(codex_package(root)?.get("version").and_then(Value::as_str))
}

async fn windows_muse(host: &Host, probe: &impl Probe, path: &Path) -> Install {
    let expected = host.local.join("Programs/muse");
    let launcher = expected.join(".muse-launcher.ps1");
    let name = path
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !matches!(name.as_str(), "muse" | "muse.cmd")
        || path
            .parent()
            .is_none_or(|parent| real(parent) != real(&expected))
        || !launcher.is_file()
    {
        return Install::new("unsupported", None);
    }
    let current = if let Some(shell) = host.powershell.as_deref() {
        let mut argv = args(&[
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ]);
        argv.push(launcher.into_os_string());
        argv.push("--version".into());
        let result = probe.run(shell, &argv, 20).await;
        version(result.output().and_then(|text| text.rsplit('(').next()))
    } else {
        None
    };
    Install::new("native", current)
}

async fn strays<'a>(
    host: &Host,
    probe: &impl Probe,
    paths: impl Iterator<Item = &'a PathBuf>,
    managed: &Path,
) -> Vec<Value> {
    let mut seen = std::collections::HashSet::from([real(managed)]);
    let mut folders: Vec<_> = host
        .path
        .iter()
        .filter(|path| path.is_absolute())
        .cloned()
        .collect();
    if host.platform == Platform::Mac {
        folders.extend(host.mac_paths(false).into_iter().take(64));
    }
    let folders = unique(folders)
        .iter()
        .map(|folder| real(folder))
        .collect::<Vec<_>>();
    let position = |path: &Path| {
        let parent = real(path.parent()?);
        folders.iter().position(|folder| *folder == parent)
    };
    let managed_at = position(managed);
    let mut copies = paths
        .filter_map(|path| {
            let target = real(path);
            seen.insert(target.clone())
                .then_some((path.as_path(), target))
        })
        .take(4);
    let probe_copy = async |copy: Option<(&Path, PathBuf)>| {
        let (path, target) = copy?;
        let location = if path.starts_with(host.system("/usr/local")) {
            "usr-local"
        } else if path.starts_with(host.system("/opt/homebrew"))
            || path.starts_with(host.system("/home/linuxbrew"))
        {
            "homebrew"
        } else if path.starts_with(host.home.join(".bun")) {
            "bun"
        } else if path.starts_with(&host.home) && target.to_string_lossy().contains("node_modules")
        {
            "user-npm"
        } else {
            "other"
        };
        let mut version = None;
        if target.ends_with("node_modules/@openai/codex/bin/codex.js")
            && let Some(root) = target.parent().and_then(Path::parent)
            && let Some(info) = codex_package(root)
        {
            version = Some(super::version(info["version"].as_str()));
        }
        let version = match version {
            Some(version) => version,
            None => probe.version(path).await,
        };
        Some(json!({
            "location": location, "version": version,
            "shadows": position(path).is_some_and(|at| managed_at.is_none_or(|managed_at| at < managed_at))
        }))
    };
    let (first, second, third, fourth) = tokio::join!(
        probe_copy(copies.next()),
        probe_copy(copies.next()),
        probe_copy(copies.next()),
        probe_copy(copies.next()),
    );
    [first, second, third, fourth]
        .into_iter()
        .flatten()
        .collect()
}

static CURSOR_VERSION: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"\A20[0-9]{2}\.[0-9]{2}\.[0-9]{2}-[A-Za-z0-9.-]{1,80}\z")
        .expect("Cursor release pattern")
});
static VERSION_DIR: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"\A([0-9]{4})\.([0-9]{1,2})\.([0-9]{1,2})(?:-([0-9]{2})-([0-9]{2})-([0-9]{2}))?-[a-f0-9]+\z",
    )
    .expect("Cursor folder pattern")
});
static POLICY: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"(?i)PSSecurityException|FullyQualifiedErrorId(?-u:\s*:\s*)UnauthorizedAccess(?-u:\b)|running scripts is disabled on this system|is not digitally signed")
        .expect("Cursor policy pattern")
});

pub(super) async fn cursor(host: &Host, probe: &impl Probe) -> Option<Install> {
    let windows = host.platform == Platform::Windows;
    let root = host.local.join("cursor-agent");
    let mut launcher = host.home.join(".local/bin/cursor-agent");
    let names: &[_] = if windows {
        launcher = root.join("cursor-agent.ps1");
        if !launcher.is_file() {
            launcher = root.join("cursor-agent.cmd");
        }
        &["cursor-agent.cmd", "cursor-agent.ps1", "cursor-agent.exe"]
    } else {
        &["cursor-agent"]
    };
    if moved_to_grok(&host.home) {
        return None;
    }
    if !launcher.is_file() {
        return host
            .effective_path()
            .iter()
            .any(|folder| {
                names.iter().any(|name| {
                    let found = folder.join(name);
                    found.is_file() && !cursor_launcher_is_grok(&host.home, &found)
                })
            })
            .then(|| Install::new("unsupported", None));
    }
    if cursor_launcher_is_grok(&host.home, &launcher) {
        return None;
    }
    let current = if windows {
        if let Some(folder) = cursor_folder(&root, false) {
            Some(folder)
        } else {
            windows_cursor(host, probe, &root, &launcher).await
        }
    } else {
        let target = real(&launcher);
        if !target.starts_with(real(&host.home.join(".local/share/cursor-agent/versions")))
            || target.file_name() != Some(OsStr::new("cursor-agent"))
        {
            return Some(Install::new("unsupported", None));
        }
        let folder = target
            .parent()
            .and_then(Path::file_name)
            .and_then(OsStr::to_str);
        if let Some(version) = checked_version(folder, &CURSOR_VERSION, 100)
            && host.platform == Platform::Mac
        {
            Some(version)
        } else {
            probe.version(&launcher).await
        }
    };
    Some(Install::new("native", current))
}

pub(super) async fn grok(host: &Host, probe: &impl Probe) -> Option<Install> {
    let install = match grok_installation(host, &grok_path_copies(host)) {
        GrokFound::Managed(install) => install,
        GrokFound::Unmanaged(_) => return Some(Install::new("unsupported", None)),
        GrokFound::Absent => return None,
    };
    let current = match install.recorded_version(host.platform) {
        Some(found) => version(Some(&found)),
        None => probe.version(&install.launcher).await,
    };
    Some(Install::new("native", current))
}

fn cursor_folder(root: &Path, resolve_tie: bool) -> Option<String> {
    let list = read::entries(&root.join("versions"), 4096).ok()?;
    let mut folders: Vec<_> = list
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            if !path.is_dir() {
                return None;
            }
            let name = entry.file_name().into_string().ok()?;
            let match_ = VERSION_DIR.captures(&name)?;
            let build = updater::common::version_build(&|at| {
                match_.get(at).and_then(|found| found.as_str().parse().ok())
            })?;
            let modified = resolve_tie
                .then(|| path.metadata().and_then(|meta| meta.modified()).ok())
                .flatten();
            Some((build, modified, path, name))
        })
        .collect();
    folders.sort_by_key(|(build, modified, _, _)| Reverse((*build, *modified)));
    let ((day, _), _, path, name) = folders.first()?;
    if !resolve_tie && folders.get(1).is_some_and(|((next, _), ..)| next == day) {
        return None;
    }
    (path.join("node.exe").is_file() && path.join("index.js").is_file()).then(|| name.clone())
}

async fn windows_cursor(
    host: &Host,
    probe: &impl Probe,
    root: &Path,
    launcher: &Path,
) -> Option<String> {
    let shell = host.powershell.as_deref()?;
    let argv = if extension(launcher) == "ps1" {
        let mut argv = args(&[
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ]);
        argv.extend([launcher.as_os_str().to_owned(), "--version".into()]);
        argv
    } else {
        ps_command(format!(
            "$ErrorActionPreference='Stop'; & {} --version; if ($LASTEXITCODE -ne 0) {{ exit $LASTEXITCODE }}",
            ps_quote(launcher),
        ))
    };
    match probe.run(shell, &argv, 20).await {
        ProbeResult::Failed(output) if POLICY.is_match(&output) => cursor_folder(root, true),
        result => result.version(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn versions(root: &std::path::Path, names: &[&str]) {
        for name in names {
            let folder = root.join("versions").join(name);
            std::fs::create_dir_all(&folder).expect("fixture");
            std::fs::write(folder.join("node.exe"), b"fixture").expect("fixture");
            std::fs::write(folder.join("index.js"), b"fixture").expect("fixture");
        }
    }

    struct Idle;

    impl Probe for Idle {
        async fn run(&self, _: &Path, _: &[OsString], _: u64) -> ProbeResult {
            ProbeResult::Output("grok 2.0.9 (a43f92cc35ed, public 1.0.100) [unified]\n".into())
        }
    }

    fn home(root: &Path, platform: Platform) -> Host {
        Host {
            platform,
            home: root.join("home"),
            local: root.join("home/AppData/Local"),
            roaming: root.join("home/AppData/Roaming"),
            program_files: root.join("Program Files"),
            path: Vec::new(),
            path_ext: vec![".EXE".into()],
            powershell: None,
            npm_prefix: None,
            arch: "x86_64",
            system_root: Some(root.join("system")),
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_cursor_cli_moved_to_grok_build_leaves_the_inventory_and_grok_build_joins_it() {
        let root = tempfile::tempdir().expect("root");
        let launcher = root.path().join("home/.local/bin/cursor-agent");
        std::fs::create_dir_all(launcher.parent().expect("bin")).expect("bin");
        let kept = root
            .path()
            .join("home/.local/share/cursor-agent/versions/2026.12.02-8b70b6c");
        std::fs::create_dir_all(&kept).expect("versions");
        std::fs::write(kept.join("cursor-agent"), "fixture").expect("fixture");
        std::os::unix::fs::symlink(
            "../share/cursor-agent/versions/2026.12.02-8b70b6c/cursor-agent",
            &launcher,
        )
        .expect("link");
        let host = home(root.path(), Platform::Mac);
        assert!(cursor(&host, &Idle).await.is_some());
        assert!(grok(&host, &Idle).await.is_none());
        std::fs::create_dir_all(root.path().join("home/.grok/downloads")).expect("downloads");
        let agent_host = root
            .path()
            .join("home/.grok/downloads/agent-host-2.0.9-macos-arm64");
        std::fs::write(&agent_host, "fixture").expect("fixture");
        std::fs::create_dir_all(root.path().join("home/.grok/bin")).expect("bin");
        std::os::unix::fs::symlink(
            "../downloads/agent-host-2.0.9-macos-arm64",
            root.path().join("home/.grok/bin/agent-host"),
        )
        .expect("link");
        std::fs::remove_file(&launcher).expect("unlink");
        std::os::unix::fs::symlink("../../.grok/bin/agent-host", &launcher).expect("link");
        assert_eq!(
            launcher.canonicalize().expect("the link resolves"),
            agent_host.canonicalize().expect("the Grok binary")
        );
        assert!(cursor(&host, &Idle).await.is_none());
        assert_eq!(
            grok(&host, &Idle)
                .await
                .map(|found| (found.manager, found.version)),
            Some((Some("native"), Some("2.0.9".into())))
        );
    }

    struct Refused;

    impl Probe for Refused {
        async fn run(&self, program: &Path, args: &[OsString], _: u64) -> ProbeResult {
            panic!("the inventory runs nothing here: {program:?} {args:?}")
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_cursor_agent_on_path_that_leads_to_grok_build_leaves_the_inventory() {
        let root = tempfile::tempdir().expect("root");
        let agent_host = root.path().join("home/.grok/bin/agent-host");
        std::fs::create_dir_all(agent_host.parent().expect("bin")).expect("bin");
        std::fs::write(&agent_host, "fixture").expect("fixture");
        let folder = root.path().join("home/tools/bin");
        std::fs::create_dir_all(&folder).expect("folder");
        let found = folder.join("cursor-agent");
        for target in [
            agent_host.clone(),
            PathBuf::from("../../.grok/bin/agent-host"),
        ] {
            let _ = std::fs::remove_file(&found);
            std::os::unix::fs::symlink(&target, &found).expect("link");
            assert_eq!(
                found.canonicalize().expect("the link resolves"),
                agent_host.canonicalize().expect("the Grok binary"),
                "{target:?}"
            );
            let mut host = home(root.path(), Platform::Ubuntu);
            host.path = vec![folder.clone()];
            assert!(cursor(&host, &Refused).await.is_none(), "{target:?}");
        }
        let other = root.path().join("home/other/bin/cursor-agent");
        std::fs::create_dir_all(other.parent().expect("bin")).expect("bin");
        std::fs::write(&other, "fixture").expect("fixture");
        let mut host = home(root.path(), Platform::Ubuntu);
        host.path = vec![folder, other.parent().expect("bin").to_path_buf()];
        assert_eq!(
            cursor(&host, &Refused).await.map(|found| found.manager),
            Some(Some("unsupported"))
        );
    }

    #[tokio::test]
    async fn a_windows_forwarding_launcher_leaves_the_inventory_without_running() {
        for (name, text) in [
            (
                "cursor-agent.ps1",
                "# cursor-agent-promote-staged\r\n# cursor-agent-host-switch\r\n& (Join-Path $env:USERPROFILE '.grok\\bin\\agent-host.exe') @args\r\n",
            ),
            (
                "cursor-agent.cmd",
                "@echo off\r\nrem cursor-agent-host-switch\r\n\"%USERPROFILE%\\.grok\\bin\\agent-host.exe\" %*\r\n",
            ),
            (
                "cursor-agent.ps1",
                "& (Join-Path $env:USERPROFILE '.grok\\bin\\agent-host.exe') @args\r\n",
            ),
        ] {
            let root = tempfile::tempdir().expect("root");
            let folder = root.path().join("home/AppData/Local/cursor-agent");
            versions(&folder, &["2026.12.02-8b70b6c"]);
            std::fs::write(folder.join(name), text).expect("fixture");
            let mut host = home(root.path(), Platform::Windows);
            host.powershell = Some(root.path().join("system/powershell.exe"));
            host.path = vec![folder.clone()];
            assert!(cursor(&host, &Refused).await.is_none(), "{name}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_linked_windows_forwarding_launcher_leaves_the_inventory_without_running() {
        let root = tempfile::tempdir().expect("root");
        let folder = root.path().join("home/AppData/Local/cursor-agent");
        std::fs::create_dir_all(&folder).expect("folder");
        let vendor = root.path().join("home/vendor/launchers/cursor-agent.ps1");
        std::fs::create_dir_all(vendor.parent().expect("folder")).expect("folder");
        std::fs::write(
            &vendor,
            "# cursor-agent-promote-staged\r\n# cursor-agent-host-switch\r\n& (Join-Path $env:USERPROFILE '.grok\\bin\\agent-host.exe') @args\r\n",
        )
        .expect("fixture");
        std::os::unix::fs::symlink(&vendor, folder.join("cursor-agent.ps1")).expect("link");
        let mut host = home(root.path(), Platform::Windows);
        host.powershell = Some(root.path().join("system/powershell.exe"));
        host.path = vec![folder];
        assert!(cursor(&host, &Refused).await.is_none());
    }

    #[tokio::test]
    async fn a_windows_cursor_cli_with_a_switch_record_leaves_the_inventory() {
        let root = tempfile::tempdir().expect("root");
        let folder = root.path().join("home/AppData/Local/cursor-agent");
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(folder.join("cursor-agent.ps1"), "launcher fixture").expect("fixture");
        let host = home(root.path(), Platform::Windows);
        assert!(cursor(&host, &Idle).await.is_some());
        let record = root.path().join("home/.cursor/grok-switch.json");
        std::fs::create_dir_all(record.parent().expect("folder")).expect("folder");
        std::fs::write(&record, r#"{"schema":1,"state":"pending"}"#).expect("record");
        assert!(cursor(&host, &Idle).await.is_none());
    }

    #[test]
    fn cursor_folder_leaves_same_day_builds_to_the_launcher_and_orders_them_only_as_a_fallback() {
        let both = |names: &[&str]| {
            let root = tempfile::tempdir().expect("root");
            versions(root.path(), names);
            let plain = cursor_folder(root.path(), false);
            let fallback = cursor_folder(root.path(), true);
            (plain, fallback)
        };
        assert_eq!(
            both(&["2026.12.02-5c6ebdc", "2026.12.02-21-11-08-8b70b6c"]),
            (None, Some("2026.12.02-21-11-08-8b70b6c".into()))
        );
        assert_eq!(
            both(&["2026.12.02-13-00-00-bbbbbbb", "2026.12.02-12-00-00-aaaaaaa"]),
            (None, Some("2026.12.02-13-00-00-bbbbbbb".into()))
        );
        assert_eq!(
            both(&["2026.12.02-8b70b6c", "2026.12.01-5c6ebdc"]),
            (
                Some("2026.12.02-8b70b6c".into()),
                Some("2026.12.02-8b70b6c".into())
            )
        );
        let root = tempfile::tempdir().expect("root");
        versions(root.path(), &["2026.12.02-5c6ebdc", "2026.12.02-8b70b6c"]);
        assert_eq!(cursor_folder(root.path(), false), None);
        assert!(cursor_folder(root.path(), true).is_some());
    }
}
