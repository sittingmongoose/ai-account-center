use super::*;

const MANAGED_AGY: &str = ".local/share/ai-account-center/antigravity-runtime/bin/agy";
const CODEX_PACKAGE: &str = "@openai/codex";

pub(super) async fn detect(host: &Host, probe: &impl Probe, name: &str) -> Option<Install> {
    let home = &host.home;
    let managed_root = match name {
        "codex" => Some(home.join(".codex/packages/standalone/releases")),
        "claude" => Some(home.join(".local/share/claude/versions")),
        _ => None,
    };
    let user_path = |path: &Path| name != "agy" || agy_user_path(host, path);
    let located = host.which_matching(name, user_path).filter(|path| {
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
        .filter(|path| path.is_file() && user_path(path))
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

fn vibe_registry_copy(host: &Host, path: &Path) -> bool {
    let root = host.home.join(".t3/tools/mistral-vibe");
    within(path, &root, host.platform) || within(&real(path), &real(&root), host.platform)
}

fn vibe_elsewhere(host: &Host) -> Option<PathBuf> {
    for name in ["vibe", "vibe-acp"] {
        if let Some(path) = host
            .which(name)
            .filter(|path| !vibe_registry_copy(host, path))
        {
            return Some(path);
        }
    }
    None
}

pub(super) async fn vibe(host: &Host, probe: &impl Probe) -> Option<Install> {
    let windows = host.platform == Platform::Windows;
    let Some(uv) = vibe_uv(host) else {
        return vibe_elsewhere(host).map(|_| Install::new("unsupported", None));
    };
    let list = probe
        .run(&uv, &args(&["--color", "never", "tool", "list"]), 20)
        .await;
    let fallback = host.home.join(".local/bin");
    match list.output().map(vibe_list) {
        Some(VibeList::Found(found)) => {
            let dir = probe
                .run(
                    &uv,
                    &args(&["--color", "never", "tool", "dir", "--bin"]),
                    20,
                )
                .await;
            let bin = dir
                .output()
                .and_then(|text| {
                    let line = text.lines().next()?.trim();
                    let path = PathBuf::from(line);
                    (path.is_absolute() && path.is_dir()).then_some(path)
                })
                .unwrap_or_else(|| fallback.clone());
            let current = vibe_acp_in(&bin, windows)
                .or_else(|| vibe_acp_in(&fallback, windows))
                .map(|_| version(Some(&found)))
                .unwrap_or_default();
            Some(Install::new("uv", current))
        }
        Some(VibeList::Absent) => vibe_elsewhere(host).map(|_| Install::new("unsupported", None)),
        Some(VibeList::Unreadable) => Some(Install::new("uv", None)),
        None => vibe_acp_in(&fallback, windows).map(|_| Install::new("uv", None)),
    }
}

pub(super) async fn grok(host: &Host, probe: &impl Probe) -> Option<Install> {
    let install = grok_install(host)?;
    let current = match install.recorded_version(host.platform) {
        Some(found) => version(Some(&found)),
        None => probe
            .run(&install.entry, &["--version".into()], 20)
            .await
            .output()
            .and_then(super::updater::grok_version_line),
    };
    Some(Install::new("native", current))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    struct Idle;

    #[cfg(unix)]
    impl Probe for Idle {
        async fn run(&self, _: &Path, _: &[OsString], _: u64) -> ProbeResult {
            ProbeResult::Output("grok 2.0.9 (a43f92cc35ed, public 1.0.100) [unified]\n".into())
        }
    }

    #[cfg(unix)]
    struct Answers(&'static str);

    #[cfg(unix)]
    impl Probe for Answers {
        async fn run(&self, _: &Path, _: &[OsString], _: u64) -> ProbeResult {
            ProbeResult::Output(self.0.into())
        }
    }

    struct Refused;

    impl Probe for Refused {
        async fn run(&self, program: &Path, args: &[OsString], _: u64) -> ProbeResult {
            panic!("the inventory runs nothing here: {program:?} {args:?}")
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

    struct AgyFixture(PathBuf);

    impl Probe for AgyFixture {
        async fn run(&self, program: &Path, args: &[OsString], _: u64) -> ProbeResult {
            assert_eq!(program, self.0);
            assert_eq!(args, [OsString::from("--version")]);
            ProbeResult::Output("agy 1.5.25".into())
        }
    }

    fn fixture_program(path: &Path) {
        std::fs::create_dir_all(path.parent().expect("fixture folder"))
            .expect("make fixture folder");
        std::fs::write(path, "fixture program").expect("write fixture program");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
                .expect("make fixture executable");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn agy_inventory_skips_a_managed_symlink_before_probing() {
        let dir = tempfile::tempdir().expect("fixture root");
        let root = dir.path();
        let managed = root
            .join("another-home/.t3/tools/antigravity-acp/linux-x64/versions/current/antigravity");
        fixture_program(&managed);
        let first = root.join("first");
        std::fs::create_dir(&first).expect("first PATH folder");
        std::os::unix::fs::symlink(&managed, first.join("agy")).expect("fixture symlink");

        let mut host = home(root, Platform::Ubuntu);
        let standalone = root.join("second/agy");
        host.path = vec![
            first,
            standalone.parent().expect("standalone PATH folder").into(),
        ];
        assert!(detect(&host, &Refused, "agy").await.is_none());
        fixture_program(&standalone);
        let row = detect(&host, &AgyFixture(standalone), "agy")
            .await
            .expect("standalone agy");
        assert_eq!(row.version.as_deref(), Some("1.5.25"));
    }

    #[tokio::test]
    async fn agy_inventory_skips_a_windows_managed_path_before_probing() {
        let dir = tempfile::tempdir().expect("fixture root");
        let root = dir.path();
        let managed =
            root.join("home/.T3/Tools/ANTIGRAVITY-ACP/win32-x64/versions/current/agy.exe");
        fixture_program(&managed);
        let standalone = root.join("standalone/agy.exe");
        let mut host = home(root, Platform::Windows);
        host.path = vec![
            managed.parent().expect("managed PATH folder").into(),
            standalone.parent().expect("standalone PATH folder").into(),
        ];
        assert!(detect(&host, &Refused, "agy").await.is_none());
        fixture_program(&standalone);
        let row = detect(&host, &AgyFixture(standalone), "agy")
            .await
            .expect("standalone agy");
        assert_eq!(row.version.as_deref(), Some("1.5.25"));
    }

    #[tokio::test]
    async fn agy_inventory_skips_the_managed_copy_in_a_custom_t3_home() {
        let dir = tempfile::tempdir().expect("fixture root");
        let root = dir.path();
        let tools = root.join("srv/t3/tools/antigravity-acp");
        let managed = tools.join("linux-x64/versions/current/agy");
        fixture_program(&managed);
        let standalone = tools.join("not-a-platform/agy");
        let mut host = home(root, Platform::Ubuntu);
        host.path = vec![
            managed.parent().expect("managed PATH folder").into(),
            standalone.parent().expect("standalone PATH folder").into(),
        ];

        assert!(detect(&host, &Refused, "agy").await.is_none());
        fixture_program(&standalone);
        let row = detect(&host, &AgyFixture(standalone), "agy")
            .await
            .expect("standalone agy outside the managed platform shape");
        assert_eq!(row.version.as_deref(), Some("1.5.25"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn grok_build_joins_the_inventory_only_through_its_standard_entry() {
        let root = tempfile::tempdir().expect("root");
        let download = root
            .path()
            .join("home/.grok/downloads/agent-host-2.0.9-macos-arm64");
        std::fs::create_dir_all(download.parent().expect("downloads")).expect("downloads");
        std::fs::write(&download, "fixture").expect("fixture");
        let mut host = home(root.path(), Platform::Mac);
        let elsewhere = root.path().join("home/opt/bin");
        std::fs::create_dir_all(&elsewhere).expect("bin");
        std::os::unix::fs::symlink(&download, elsewhere.join("grok")).expect("link");
        host.path = vec![elsewhere];
        assert!(grok(&host, &Refused).await.is_none());
        std::fs::create_dir_all(root.path().join("home/.grok/bin")).expect("bin");
        std::os::unix::fs::symlink(
            "../downloads/agent-host-2.0.9-macos-arm64",
            root.path().join("home/.grok/bin/agent-host"),
        )
        .expect("link");
        assert_eq!(
            grok(&host, &Refused)
                .await
                .map(|found| (found.manager, found.version)),
            Some((Some("native"), Some("2.0.9".into())))
        );
        let ubuntu = home(root.path(), Platform::Ubuntu);
        assert_eq!(
            grok(&ubuntu, &Idle).await.map(|found| found.version),
            Some(Some("2.0.9".into()))
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_probed_grok_build_takes_only_its_own_version_line() {
        let root = tempfile::tempdir().expect("root");
        let bin = root.path().join("home/.grok/bin");
        std::fs::create_dir_all(&bin).expect("bin");
        std::fs::write(bin.join("agent-host"), "fixture").expect("fixture");
        let ubuntu = home(root.path(), Platform::Ubuntu);
        for (output, expected) in [
            (
                "dependency 7.6.5-build-note\ngrok 2.0.9 (a43f92cc35ed, public 1.0.100) [unified]\n",
                Some("2.0.9"),
            ),
            ("grok 2.0.9 (a43f92cc35ed)\n", Some("2.0.9")),
            ("dependency 7.6.5-build-note\n", None),
            ("grok 2.0.9-build-note (a43f92cc35ed)\n", None),
            ("", None),
        ] {
            assert_eq!(
                grok(&ubuntu, &Answers(output))
                    .await
                    .map(|found| (found.manager, found.version)),
                Some((Some("native"), expected.map(str::to_owned))),
                "{output}"
            );
        }
    }

    struct UvProbe {
        bin: PathBuf,
        listed: Option<&'static str>,
    }

    impl Probe for UvProbe {
        async fn run(&self, program: &Path, args: &[OsString], _: u64) -> ProbeResult {
            assert!(
                program.file_name().is_some_and(|name| {
                    name.to_string_lossy().to_lowercase().starts_with("uv")
                }),
                "only uv runs for the Vibe inventory: {program:?}"
            );
            let words: Vec<String> = args
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            assert_eq!(&words[..2], ["--color", "never"]);
            if words[2..] == ["tool", "dir", "--bin"] {
                return ProbeResult::Output(format!("{}\n", self.bin.to_string_lossy()));
            }
            assert_eq!(&words[2..], ["tool", "list"]);
            ProbeResult::Output(match self.listed {
                Some(version) => format!("mistral-vibe v{version}\n- vibe\n- vibe-acp\n"),
                None => "other-tool v1.0.0\n- other\n".into(),
            })
        }
    }

    #[tokio::test]
    async fn mistral_vibe_joins_the_inventory_only_through_its_uv_tool_install() {
        let root = tempfile::tempdir().expect("root");
        let bin = root.path().join("home/.local/bin");
        fixture_program(&bin.join("uv"));
        fixture_program(&bin.join("vibe-acp"));
        let host = home(root.path(), Platform::Ubuntu);
        let found = vibe(
            &host,
            &UvProbe {
                bin: bin.clone(),
                listed: Some("3.2.4"),
            },
        )
        .await
        .expect("uv install");
        assert_eq!(
            (found.manager, found.version.as_deref()),
            (Some("uv"), Some("3.2.4"))
        );
        let absent = vibe(
            &host,
            &UvProbe {
                bin: bin.clone(),
                listed: None,
            },
        )
        .await;
        assert!(absent.is_none(), "uv alone is not a Vibe install");
        let registry = root.path().join("home/.t3/tools/mistral-vibe/3.2.1");
        fixture_program(&registry.join("vibe-acp"));
        let mut host = home(root.path(), Platform::Ubuntu);
        host.path = vec![registry];
        std::fs::remove_file(bin.join("uv")).expect("remove uv");
        assert!(
            vibe(&host, &Refused).await.is_none(),
            "a T3 registry copy alone never joins the inventory"
        );
        let pip = root.path().join("home/pip-bin/vibe");
        fixture_program(&pip);
        host.path = vec![pip.parent().expect("folder").to_path_buf()];
        let elsewhere = vibe(&host, &Refused).await.expect("elsewhere copy");
        assert_eq!(elsewhere.manager, Some("unsupported"));
    }

    #[tokio::test]
    async fn a_windows_grok_build_reads_the_version_file_beside_its_standard_entry() {
        let root = tempfile::tempdir().expect("root");
        let bin = root.path().join("home/.grok/bin");
        std::fs::create_dir_all(&bin).expect("bin");
        std::fs::write(bin.join("grok.exe"), "fixture").expect("fixture");
        std::fs::write(bin.join("agent-host.version"), "2.0.9\n").expect("fixture");
        let host = home(root.path(), Platform::Windows);
        assert!(grok(&host, &Refused).await.is_none());
        std::fs::write(bin.join("agent-host.exe"), "fixture").expect("fixture");
        assert_eq!(
            grok(&host, &Refused).await.map(|found| found.version),
            Some(Some("2.0.9".into()))
        );
    }
}
