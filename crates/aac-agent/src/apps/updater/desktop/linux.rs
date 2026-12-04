use super::{failed, result, version_tuple};
use crate::apps::Host;
use crate::apps::updater::{
    AppRow, CommandSpec, Context, Installed, Probe, Process, Status, UpdateFailure,
    common::version_text,
    processes::{self, same_process},
    shared,
};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::time::Duration;

fn package(app_id: &str) -> (&'static str, &'static str) {
    if app_id == "codex-desktop" {
        ("chatgpt", "/usr/lib/chatgpt/ChatGPT")
    } else {
        ("claude-desktop", "/usr/lib/claude-desktop/claude-desktop")
    }
}

const CODEX_APT_ORIGIN: &str = "https://persistent.oaistatic.com/codex-app-prod/linux/deb ";
const APT_LOCK_FILES: [&str; 3] = [
    "/var/lib/dpkg/lock-frontend",
    "/var/lib/dpkg/lock",
    "/var/cache/apt/archives/lock",
];
const APT_LOCK_TIMEOUT: &str = "DPkg::Lock::Timeout=15";

pub(super) async fn detect(cx: &Context, app_id: &'static str) -> Option<Installed> {
    let (name, executable) = package(app_id);
    let path = cx.host.system(executable);
    if !path.is_file() {
        return None;
    }
    let spec = CommandSpec::new(["/usr/bin/dpkg-query", "-W", "-f=${Version}", name])
        .timeout(Duration::from_secs(20))
        .capture();
    let (version, probe, root) = match cx.run(&spec).await {
        Ok(output) => {
            let version = version_text(&output.stdout);
            let probe = if version.is_some() {
                Probe::Ok
            } else {
                Probe::Failed
            };
            (
                version,
                probe,
                path.parent().map(std::path::Path::to_path_buf),
            )
        }
        Err(failure) if failure.code == "timeout" => (None, Probe::Timeout, None),
        Err(_) => (None, Probe::Failed, None),
    };
    let mut install = Installed::new(app_id, cx.platform, path, version, "apt");
    install.identity = Some(name.to_owned());
    install.probe = probe;
    install.package_root = root;
    Some(install)
}

pub(super) fn apt_package_sources(policy: &str) -> Vec<String> {
    policy
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            (fields.len() > 1
                && fields[0].bytes().all(|byte| byte.is_ascii_digit())
                && (fields[1].contains('/') || fields[1].contains(':'))
                && fields[1] != "/var/lib/dpkg/status")
                .then(|| fields[1].to_owned())
        })
        .collect()
}

fn candidate(policy: &str) -> Option<String> {
    policy
        .lines()
        .find(|line| line.trim().starts_with("Candidate:"))
        .and_then(|line| line.split_once(':'))
        .and_then(|(_, rest)| version_text(rest))
}

pub(super) fn trusted_codex_candidate(madison: &str, candidate: &str) -> bool {
    madison.lines().any(|line| {
        let parts: Vec<&str> = line.split('|').map(str::trim).collect();
        parts.len() == 3
            && version_text(parts[1]).as_deref() == Some(candidate)
            && parts[2].starts_with(CODEX_APT_ORIGIN)
    })
}

fn sudo(args: &[&str]) -> CommandSpec {
    let mut argv = vec!["/usr/bin/sudo", "-n"];
    argv.extend_from_slice(args);
    CommandSpec::new(argv)
}

pub(super) fn apt_refresh() -> CommandSpec {
    sudo(&["/usr/bin/apt-get", "update", "-qq"])
        .timeout(Duration::from_secs(180))
        .label("apt-get update")
}

pub(super) fn apt_install(package: &str) -> CommandSpec {
    sudo(&[
        "/usr/bin/apt-get",
        "-o",
        APT_LOCK_TIMEOUT,
        "install",
        "--only-upgrade",
        "-y",
        package,
    ])
    .timeout(Duration::from_secs(180))
    .env("DEBIAN_FRONTEND", "noninteractive")
    .label("apt-get install")
}

pub(super) fn apt_lock_refused(output: &str) -> bool {
    output.lines().any(|line| {
        let line = line.trim().to_ascii_lowercase();
        line.starts_with("e: ") && line.contains("lock")
    })
}

fn device_parts(device: u64) -> (u64, u64) {
    (
        ((device >> 8) & 0xfff) | ((device >> 32) << 12),
        (device & 0xff) | ((device >> 12) & 0xfff00),
    )
}

fn locked_file(field: &str) -> Option<(u64, u64, u64)> {
    let (device, inode) = field.rsplit_once(':')?;
    let (major, minor) = device.rsplit_once(':')?;
    Some((
        u64::from_str_radix(major, 16).ok()?,
        u64::from_str_radix(minor, 16).ok()?,
        inode.parse().ok()?,
    ))
}

fn same_file(locked: (u64, u64, u64), stat: (u64, u64)) -> bool {
    let (major, minor) = device_parts(stat.0);
    locked.2 == stat.1 && (major == 0 || (locked.0, locked.1) == (major, minor))
}

pub(super) fn locks_held(table: &str, files: &[(u64, u64)]) -> bool {
    table.lines().any(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        fields.contains(&"WRITE")
            && fields
                .iter()
                .filter_map(|field| locked_file(field))
                .any(|locked| files.iter().any(|file| same_file(locked, *file)))
    })
}

pub(super) fn apt_locks_held(host: &Host) -> bool {
    #[cfg(unix)]
    let files: Vec<(u64, u64)> = APT_LOCK_FILES
        .iter()
        .filter_map(|path| std::fs::metadata(host.system(path)).ok())
        .map(|info| (info.dev(), info.ino()))
        .collect();
    #[cfg(not(unix))]
    let files: Vec<(u64, u64)> = Vec::new();
    locks_held(
        &std::fs::read_to_string("/proc/locks").unwrap_or_default(),
        &files,
    )
}

pub(super) async fn update(cx: &Context, install: &Installed) -> AppRow {
    let mut contexts = Vec::new();
    match flow(cx, install, &mut contexts).await {
        Ok(row) => row,
        Err(failure) => {
            if !contexts.is_empty() {
                let live = processes::live_contexts(cx, &contexts).await;
                let closed: Vec<Process> = contexts
                    .iter()
                    .filter(|item| !live.iter().any(|other| same_process(item, other)))
                    .cloned()
                    .collect();
                let _ = processes::restart_desktops(cx, install, &closed).await;
            }
            if apt_lock_refused(&failure.output) {
                cx.record(|record| record.installer_output(&failure.output));
                let version = install.version.as_deref();
                return result(
                    install,
                    Status::ActionRequired,
                    version,
                    version,
                    Some("apt_lock_held"),
                    false,
                    0,
                );
            }
            failed(install, failure.code)
        }
    }
}

async fn flow(
    cx: &Context,
    install: &Installed,
    contexts: &mut Vec<Process>,
) -> Result<AppRow, UpdateFailure> {
    let before = install.version.as_deref();
    let identity = install.identity.as_deref().unwrap_or_default();
    cx.run(&apt_refresh()).await?;
    let policy = cx
        .run(
            &CommandSpec::new(["/usr/bin/apt-cache", "policy", identity])
                .timeout(Duration::from_secs(15))
                .capture(),
        )
        .await?
        .stdout;
    let candidate = candidate(&policy).ok_or_else(|| UpdateFailure::new("version_unknown"))?;
    if apt_package_sources(&policy).is_empty() {
        return Ok(result(
            install,
            Status::ActionRequired,
            before,
            before,
            Some("source_disabled"),
            false,
            0,
        ));
    }
    let codex = install.app_id == "codex-desktop";
    let retry_restart = codex && {
        let marker = shared::pending_marker(&super::restart_marker(cx, install.app_id));
        shared::marker_owes_restart(&marker) || shared::marker_applies_to(&marker, before)
    };
    let not_newer = version_tuple(Some(&candidate)) <= version_tuple(before);
    if not_newer && !retry_restart {
        return Ok(result(
            install,
            Status::Current,
            before,
            before,
            None,
            false,
            0,
        ));
    }
    if codex {
        let madison = cx
            .run(
                &CommandSpec::new(["/usr/bin/apt-cache", "madison", "chatgpt"])
                    .timeout(Duration::from_secs(15))
                    .capture(),
            )
            .await?
            .stdout;
        if !trusted_codex_candidate(&madison, &candidate) {
            return Err(UpdateFailure::new("signature_failed"));
        }
        let seconds = cx.remaining().as_secs().clamp(30, 420);
        let restart_only = retry_restart && not_newer;
        let expected = if restart_only {
            before.unwrap_or_default()
        } else {
            candidate.as_str()
        };
        let locked = || {
            apt_locks_held(&cx.host).then(|| {
                result(
                    install,
                    Status::ActionRequired,
                    before,
                    before,
                    Some("apt_lock_held"),
                    false,
                    0,
                )
            })
        };
        if !restart_only && let Some(row) = locked() {
            return Ok(row);
        }
        return Ok(super::bridge::codex_bridge(
            cx,
            super::bridge::BridgeMode::Desktop,
            Some(expected),
            restart_only,
            seconds,
        )
        .await);
    }
    if apt_locks_held(&cx.host) {
        return Ok(result(
            install,
            Status::ActionRequired,
            before,
            before,
            Some("apt_lock_held"),
            false,
            0,
        ));
    }
    *contexts = processes::main_contexts(cx, install).await?;
    let forced =
        processes::terminate_desktops(cx, install, contexts, Duration::from_secs(15), || Ok(()))
            .await?;
    cx.run(&apt_install(identity)).await?;
    let refreshed = detect(cx, install.app_id)
        .await
        .filter(|found| found.version.as_deref() != before)
        .ok_or_else(|| UpdateFailure::new("version_unknown"))?;
    let after = refreshed.version.as_deref();
    let restarted = match processes::restart_desktops(cx, &refreshed, contexts).await {
        Ok(restarted) => restarted,
        Err(_) => {
            return Ok(result(
                install,
                Status::RestartFailed,
                before,
                after,
                Some("restart_failed"),
                true,
                0,
            ));
        }
    };
    let mut row = result(
        install,
        Status::Updated,
        before,
        after,
        None,
        true,
        restarted,
    );
    row.forced_stops = Some(forced);
    Ok(row)
}
