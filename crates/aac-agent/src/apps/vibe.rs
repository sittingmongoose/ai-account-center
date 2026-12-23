use super::*;

pub(super) const UV: &str = "uv";
pub(super) const PACKAGE: &str = "mistral-vibe";
pub(super) const ACP: &str = "vibe-acp";
pub(super) const PROGRAMS: [&str; 3] = ["vibe", ACP, "vibe-app-server"];
pub(super) const LIST: [&str; 4] = ["--color", "never", "tool", "list"];
pub(super) const BIN_DIR: [&str; 5] = ["--color", "never", "tool", "dir", "--bin"];
pub(super) const TOOLS_DIR: [&str; 4] = ["--color", "never", "tool", "dir"];

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Listed {
    Absent,
    Unreadable,
    Found(String),
}

pub(super) fn listed(text: &str) -> Listed {
    let Some(mut words) = text
        .lines()
        .map(str::split_whitespace)
        .find_map(|mut words| (words.next() == Some(PACKAGE)).then_some(words))
    else {
        return Listed::Absent;
    };
    let version = words.next().and_then(|word| word.strip_prefix('v'));
    release(version).map_or(Listed::Unreadable, Listed::Found)
}

pub(super) fn release(version: Option<&str>) -> Option<String> {
    checked_version(version, &RELEASE, 32)
}

pub(super) fn told_folder(output: &str) -> Option<PathBuf> {
    let folder = PathBuf::from(output.lines().next()?.trim());
    folder.is_absolute().then_some(folder)
}

pub(super) fn acp_in(host: &Host, bin_dir_output: &str) -> Option<PathBuf> {
    host.program_in(&told_folder(bin_dir_output)?, ACP, |_| true)
}

pub(super) fn tool_in(tools_dir_output: &str) -> Option<PathBuf> {
    Some(told_folder(tools_dir_output)?.join(PACKAGE))
}

fn user_bin(host: &Host) -> PathBuf {
    host.home.join(".local").join("bin")
}

pub(super) fn uv(host: &Host) -> Option<PathBuf> {
    host.which(UV)
        .or_else(|| host.program_in(&user_bin(host), UV, |_| true))
}

pub(super) fn t3_copies(host: &Host) -> PathBuf {
    host.home.join(".t3").join("tools").join(PACKAGE)
}

pub(super) fn copies(host: &Host) -> Vec<PathBuf> {
    let t3 = t3_copies(host);
    let t3_real = real(&t3);
    let own = |path: &Path| {
        !within(path, &t3, host.platform) && !within(&real(path), &t3_real, host.platform)
    };
    let mut folders = host.effective_path();
    folders.push(user_bin(host));
    unique(folders)
        .iter()
        .filter_map(|folder| {
            PROGRAMS
                .iter()
                .find_map(|name| host.program_in(folder, name, own))
        })
        .collect()
}

pub(super) async fn inventory(host: &Host, probe: &impl Probe) -> Option<Install> {
    let any_copy = |manager| copies(host).first().map(|_| Install::new(manager, None));
    let Some(uv) = uv(host) else {
        return any_copy("unsupported");
    };
    let list = probe.run(&uv, &args(&LIST), 20).await;
    let version = match list.output().map(listed) {
        Some(Listed::Found(version)) => version,
        Some(Listed::Absent) => return any_copy("unsupported"),
        Some(Listed::Unreadable) => return Some(Install::new(UV, None)),
        None => return any_copy(UV),
    };
    let folder = probe.run(&uv, &args(&BIN_DIR), 20).await;
    let runs = folder.output().and_then(|text| acp_in(host, text));
    Some(Install::new(UV, runs.map(|_| version)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uvs_list_names_one_release_of_the_vibe_package() {
        for (text, expected) in [
            (
                "black v26.1.0\n- black\nmistral-vibe v3.2.8\n- vibe\n",
                Listed::Found("3.2.8".into()),
            ),
            (
                "mistral-vibe v3.2.8 (/home/x/.local/share/uv/tools/mistral-vibe)\r\n",
                Listed::Found("3.2.8".into()),
            ),
            ("mistral-vibe-helper v3.2.8\n- vibe\n", Listed::Absent),
            ("No tools installed\n", Listed::Absent),
            ("", Listed::Absent),
            ("mistral-vibe\n", Listed::Unreadable),
            ("mistral-vibe v3.3.0rc1\n", Listed::Unreadable),
            ("mistral-vibe vbanana\n", Listed::Unreadable),
        ] {
            assert_eq!(listed(text), expected, "{text:?}");
        }
    }

    struct Uv {
        list: ProbeText,
        bin: PathBuf,
    }

    type ProbeText = Option<&'static str>;

    impl Probe for Uv {
        async fn run(&self, program: &Path, words: &[OsString], _: u64) -> ProbeResult {
            assert!(program.ends_with(".local/bin/uv"), "{program:?}");
            if words == args(&LIST) {
                return self
                    .list
                    .map_or(ProbeResult::Failed, |text| ProbeResult::Output(text.into()));
            }
            assert_eq!(words, args(&BIN_DIR));
            ProbeResult::Output(format!("{}\n", self.bin.display()))
        }
    }

    fn program(path: &Path) {
        std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
        std::fs::write(path, "fixture").expect("program");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("mode");
        }
    }

    #[tokio::test]
    async fn the_inventory_counts_uvs_install_and_names_any_other_unsupported() {
        const LISTED: ProbeText = Some("mistral-vibe v3.2.8\n- vibe\n");
        const EMPTY: ProbeText = Some("No tools installed\n");
        for (list, copy, expected) in [
            (LISTED, Some("uv-bin/vibe-acp"), Some((UV, Some("3.2.8")))),
            (LISTED, None, Some((UV, None))),
            (EMPTY, None, None),
            (EMPTY, Some(".local/bin/vibe"), Some(("unsupported", None))),
            (EMPTY, Some(".t3/tools/mistral-vibe/3.2.1/vibe-acp"), None),
            (None, None, None),
            (None, Some(".local/bin/vibe"), Some((UV, None))),
        ] {
            let root = tempfile::tempdir().expect("root");
            let home = root.path().join("home");
            program(&home.join(".local/bin/uv"));
            let mut path = Vec::new();
            if let Some(copy) = copy {
                program(&home.join(copy));
                path.push(home.join(copy).parent().expect("folder").to_path_buf());
            }
            let host = Host {
                platform: Platform::Ubuntu,
                local: home.join("AppData/Local"),
                roaming: home.join("AppData/Roaming"),
                program_files: root.path().join("Program Files"),
                path,
                path_ext: Vec::new(),
                powershell: None,
                npm_prefix: None,
                arch: "x86_64",
                system_root: Some(root.path().join("system")),
                home: home.clone(),
            };
            let bin = home.join("uv-bin");
            let found = inventory(&host, &Uv { list, bin }).await;
            assert_eq!(
                found
                    .as_ref()
                    .map(|found| (found.manager.expect("manager"), found.version.as_deref())),
                expected,
                "{list:?} {copy:?}"
            );
        }
    }
}
