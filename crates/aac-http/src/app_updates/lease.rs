use super::Job;
use aac_core::{Cause, Failure};
use aac_files::presence::{self, Presence};
use serde_json::{Value, json};
use std::{
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const LOCK: &str = "dashboard-update.lock";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Activity {
    Gone,
    Active,
    Uncertain,
}

#[derive(PartialEq, Eq)]
pub(super) enum Lease {
    Missing,
    Observed(Owner),
    Unreadable,
}

#[derive(PartialEq, Eq)]
pub(super) struct Owner {
    bytes: Option<Vec<u8>>,
    modified: Option<SystemTime>,
    generation: Option<String>,
    activity: Activity,
}

impl Lease {
    pub(super) fn read(root: &Path) -> Self {
        match presence::observe(&root.join(LOCK)) {
            Ok(Some(observed)) => Self::Observed(Owner::read(&observed)),
            Ok(None) => Self::Missing,
            Err(_) => Self::Unreadable,
        }
    }

    pub(super) fn activity(&self, job: &Job) -> Activity {
        match self {
            Self::Missing => Activity::Gone,
            Self::Unreadable => Activity::Uncertain,
            Self::Observed(owner) if owner.activity == Activity::Gone => Activity::Gone,
            Self::Observed(owner) => match &owner.generation {
                Some(id) if *id == job.id => owner.activity,
                Some(_) => Activity::Gone,
                None if owner.activity == Activity::Active => {
                    let published_ms = owner
                        .modified
                        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                        .map(|age| age.as_millis());
                    let start_ms = chrono::DateTime::parse_from_rfc3339(&job.started_at)
                        .ok()
                        .and_then(|start| u128::try_from(start.timestamp_millis()).ok());
                    match published_ms.zip(start_ms) {
                        Some((marker, job)) if marker <= job => Activity::Active,
                        Some(_) => Activity::Gone,
                        None => Activity::Uncertain,
                    }
                }
                None => Activity::Uncertain,
            },
        }
    }
}

impl Owner {
    fn read(observed: &presence::Observed) -> Self {
        let raw = observed
            .bytes
            .as_deref()
            .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok());
        let generation = raw
            .as_ref()
            .and_then(|raw| raw["jobId"].as_str())
            .map(str::to_owned);
        let activity = raw
            .as_ref()
            .and_then(|raw| {
                let pid = i32::try_from(raw["pid"].as_u64()?).ok()?;
                (pid > 0).then(|| probe(pid, raw["identity"].as_str(), observed.modified))
            })
            .unwrap_or_else(|| {
                if observed
                    .modified
                    .and_then(|time| time.elapsed().ok())
                    .is_some_and(|age| age >= Duration::from_secs(5))
                {
                    Activity::Gone
                } else {
                    Activity::Uncertain
                }
            });
        Self {
            bytes: observed.bytes.clone(),
            modified: observed.modified,
            generation,
            activity,
        }
    }
}

pub(super) fn busy() -> Failure {
    Failure::new(Cause::Busy, "app update lease already active")
}

pub(super) fn claim(root: &Path, job_id: &str) -> Result<Presence, Failure> {
    let restart = root.join("t3-restart.lock");
    let restarting = || {
        Ok::<_, Failure>(
            presence::observe(&restart)?
                .as_ref()
                .is_some_and(|observed| Owner::read(observed).activity != Activity::Gone),
        )
    };
    if restarting()? {
        return Err(busy());
    }
    let lock = root.join(LOCK);
    let pid = std::process::id();
    let identity = fingerprint(pid as i32, false)
        .ok_or_else(|| Failure::new(Cause::Refused, "could not identify the app update writer"))?;
    let bytes = json!({"pid":pid,"identity":identity.id,"jobId":job_id}).to_string();
    let marker = match Presence::claim(&lock, bytes.as_bytes()) {
        Err(error) if error.cause == Cause::Busy => {
            if let Some(observed) = presence::observe(&lock)? {
                if Owner::read(&observed).activity != Activity::Gone {
                    return Err(busy());
                }
                presence::remove_observed(&lock, &observed)?;
                drop(observed);
            }
            Presence::claim(&lock, bytes.as_bytes())?
        }
        result => result?,
    };
    if restarting()? {
        return Err(busy());
    }
    Ok(marker)
}

fn probe(pid: i32, expected: Option<&str>, modified: Option<SystemTime>) -> Activity {
    if aac_files::process::is_dead(pid as u32) {
        return Activity::Gone;
    }
    let Some(actual) = fingerprint(pid, expected.is_none()) else {
        return Activity::Uncertain;
    };
    match expected {
        Some(expected) if expected == actual.id => Activity::Active,
        Some(_) => Activity::Gone,
        None => match actual.started.zip(modified) {
            Some((started, published)) if started > published => Activity::Gone,
            Some(_) => Activity::Active,
            None => Activity::Uncertain,
        },
    }
}

struct Fingerprint {
    id: String,
    started: Option<SystemTime>,
}

#[cfg(target_os = "linux")]
fn fingerprint(pid: i32, need_start: bool) -> Option<Fingerprint> {
    let stat = aac_files::read_bounded(Path::new(&format!("/proc/{pid}/stat")), 16 * 1024).ok()?;
    let (_, fields) = std::str::from_utf8(&stat).ok()?.rsplit_once(')')?;
    let start = fields.split_whitespace().nth(19)?;
    let boot = aac_files::read_bounded(Path::new("/proc/sys/kernel/random/boot_id"), 128).ok()?;
    let boot = std::str::from_utf8(&boot).ok()?.trim();
    (!boot.is_empty()).then(|| Fingerprint {
        id: format!("{boot}:{start}"),
        started: need_start.then(|| linux_started(start)).flatten(),
    })
}

#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
fn linux_started(ticks: &str) -> Option<SystemTime> {
    let stats = aac_files::read_bounded(Path::new("/proc/stat"), 256 * 1024).ok()?;
    let boot_seconds = std::str::from_utf8(&stats)
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("btime "))?
        .parse::<u64>()
        .ok()?;
    let ticks_per_second = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).ok()?;
    let start_seconds = ticks.parse::<u64>().ok()?.checked_div(ticks_per_second)?;
    UNIX_EPOCH.checked_add(Duration::from_secs(
        boot_seconds.checked_add(start_seconds)?,
    ))
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
fn fingerprint(pid: i32, _: bool) -> Option<Fingerprint> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    let received = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if received != size {
        return None;
    }
    let info = unsafe { info.assume_init() };
    let seconds = info.pbi_start_tvsec;
    let micros = info.pbi_start_tvusec;
    (seconds != 0).then(|| Fingerprint {
        id: format!("mac:{seconds}:{micros}"),
        started: UNIX_EPOCH
            .checked_add(Duration::from_secs(seconds) + Duration::from_micros(micros)),
    })
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn fingerprint(pid: i32, _: bool) -> Option<Fingerprint> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, FILETIME},
        System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32) };
    if process.is_null() {
        return None;
    }
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let ok = unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) };
    unsafe { CloseHandle(process) };
    let ticks = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    let epoch_ticks = ticks.checked_sub(116_444_736_000_000_000)?;
    let seconds = epoch_ticks / 10_000_000;
    let nanos = (epoch_ticks % 10_000_000 * 100) as u32;
    (ok != 0).then(|| Fingerprint {
        id: format!("windows:{ticks}"),
        started: UNIX_EPOCH.checked_add(Duration::new(seconds, nanos)),
    })
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn fingerprint(_: i32, _: bool) -> Option<Fingerprint> {
    None
}
