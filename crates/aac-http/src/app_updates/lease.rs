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
    let identity = process_fingerprint(pid as i32, false)
        .map_err(|_| Failure::new(Cause::Refused, "could not identify the app update writer"))?;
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
    activity_of(
        process_fingerprint(pid, expected.is_none()),
        expected,
        modified,
    )
}

fn activity_of(
    actual: Result<Fingerprint, FingerprintError>,
    expected: Option<&str>,
    modified: Option<SystemTime>,
) -> Activity {
    let actual = match actual {
        Ok(actual) => actual,
        Err(FingerprintError::NotWriter) => return Activity::Gone,
        Err(FingerprintError::Unproved) => return Activity::Uncertain,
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

enum FingerprintError {
    NotWriter,
    Unproved,
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn process_fingerprint(pid: i32, need_start: bool) -> Result<Fingerprint, FingerprintError> {
    if unsafe { libc::kill(pid, 0) } != 0 {
        return Err(match std::io::Error::last_os_error().raw_os_error() {
            Some(libc::ESRCH | libc::EPERM) => FingerprintError::NotWriter,
            _ => FingerprintError::Unproved,
        });
    }
    fingerprint(pid, need_start).ok_or(FingerprintError::Unproved)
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
fn process_fingerprint(pid: i32, _: bool) -> Result<Fingerprint, FingerprintError> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::GetLastError,
        System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    if aac_files::process::is_dead(pid as u32) {
        return Err(FingerprintError::NotWriter);
    }
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32) };
    if process.is_null() {
        return Err(windows_open_error(unsafe { GetLastError() }));
    }
    let process = unsafe { OwnedHandle::from_raw_handle(process) };
    let handle = process.as_raw_handle();
    windows_fingerprint_after_owner(windows_same_user(handle), || windows_creation(handle))
}

#[cfg(windows)]
enum TokenAccess<T> {
    Readable(T),
    Denied,
}

#[cfg(windows)]
fn windows_fingerprint_after_owner(
    owner: Result<TokenAccess<bool>, FingerprintError>,
    read_creation: impl FnOnce() -> Result<Fingerprint, FingerprintError>,
) -> Result<Fingerprint, FingerprintError> {
    match owner? {
        TokenAccess::Readable(true) | TokenAccess::Denied => read_creation(),
        TokenAccess::Readable(false) => Err(FingerprintError::NotWriter),
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn windows_creation(
    process: windows_sys::Win32::Foundation::HANDLE,
) -> Result<Fingerprint, FingerprintError> {
    use windows_sys::Win32::{Foundation::FILETIME, System::Threading::GetProcessTimes};
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let ok = unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) };
    if ok == 0 {
        return Err(FingerprintError::Unproved);
    }
    let ticks = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    let epoch_ticks = ticks
        .checked_sub(116_444_736_000_000_000)
        .ok_or(FingerprintError::Unproved)?;
    let seconds = epoch_ticks / 10_000_000;
    let nanos = (epoch_ticks % 10_000_000 * 100) as u32;
    Ok(Fingerprint {
        id: format!("windows:{ticks}"),
        started: UNIX_EPOCH.checked_add(Duration::new(seconds, nanos)),
    })
}

#[cfg(windows)]
fn windows_open_error(error: u32) -> FingerprintError {
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER};
    match error {
        ERROR_ACCESS_DENIED | ERROR_INVALID_PARAMETER => FingerprintError::NotWriter,
        _ => FingerprintError::Unproved,
    }
}

#[cfg(windows)]
fn windows_token_open_error<T>(error: u32) -> Result<TokenAccess<T>, FingerprintError> {
    if error == windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED {
        Ok(TokenAccess::Denied)
    } else {
        Err(windows_open_error(error))
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn windows_same_user(
    process: windows_sys::Win32::Foundation::HANDLE,
) -> Result<TokenAccess<bool>, FingerprintError> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::{GetLastError, HANDLE},
        Security::{
            EqualSid, GetTokenInformation, SECURITY_MAX_SID_SIZE, TOKEN_QUERY, TOKEN_USER,
            TokenUser,
        },
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };

    const WORDS: usize =
        (size_of::<TOKEN_USER>() + SECURITY_MAX_SID_SIZE as usize).div_ceil(size_of::<usize>());

    fn token_user(
        process: HANDLE,
        buffer: &mut [usize; WORDS],
    ) -> Result<TokenAccess<&TOKEN_USER>, FingerprintError> {
        let mut token = std::ptr::null_mut();
        if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
            return windows_token_open_error(unsafe { GetLastError() });
        }
        let token = unsafe { OwnedHandle::from_raw_handle(token) };
        let mut written = 0;
        let read = unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                buffer.as_mut_ptr().cast(),
                size_of_val(buffer) as u32,
                &mut written,
            )
        };
        if read == 0 || (written as usize) < size_of::<TOKEN_USER>() {
            return Err(FingerprintError::Unproved);
        }
        Ok(TokenAccess::Readable(unsafe {
            &*buffer.as_ptr().cast::<TOKEN_USER>()
        }))
    }

    let mut own_buffer = [0usize; WORDS];
    let Ok(TokenAccess::Readable(ours)) =
        token_user(unsafe { GetCurrentProcess() }, &mut own_buffer)
    else {
        return Err(FingerprintError::Unproved);
    };
    let mut owner_buffer = [0usize; WORDS];
    let TokenAccess::Readable(owner) = token_user(process, &mut owner_buffer)? else {
        return Ok(TokenAccess::Denied);
    };
    if ours.User.Sid.is_null() || owner.User.Sid.is_null() {
        return Err(FingerprintError::Unproved);
    }
    Ok(TokenAccess::Readable(
        unsafe { EqualSid(ours.User.Sid, owner.User.Sid) } != 0,
    ))
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn fingerprint(_: i32, _: bool) -> Option<Fingerprint> {
    None
}

#[cfg(not(any(unix, windows)))]
fn process_fingerprint(_: i32, _: bool) -> Result<Fingerprint, FingerprintError> {
    Err(FingerprintError::Unproved)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED;

    const LIVE_CREATION: &str = "windows:133000000000000001";

    fn created() -> Fingerprint {
        Fingerprint {
            id: LIVE_CREATION.into(),
            started: Some(UNIX_EPOCH + Duration::from_secs(1)),
        }
    }

    #[test]
    fn denied_windows_writer_token_keeps_a_matching_recorded_identity_active() {
        let actual =
            windows_fingerprint_after_owner(windows_token_open_error(ERROR_ACCESS_DENIED), || {
                Ok(created())
            });
        assert!(
            activity_of(actual, Some(LIVE_CREATION), None) == Activity::Active,
            "a recorded creation time still proves the writer when the token query is denied"
        );
    }

    #[test]
    fn denied_windows_writer_token_rejects_a_different_recorded_identity() {
        let mut creation_read = false;
        let actual =
            windows_fingerprint_after_owner(windows_token_open_error(ERROR_ACCESS_DENIED), || {
                creation_read = true;
                Ok(created())
            });
        assert!(
            creation_read,
            "the recorded identity must be checked even when the token is denied"
        );
        assert!(activity_of(actual, Some("windows:133000000000000000"), None) == Activity::Gone);
    }

    #[test]
    fn denied_windows_writer_token_checks_when_a_legacy_owner_started() {
        let denied = || {
            windows_fingerprint_after_owner(windows_token_open_error(ERROR_ACCESS_DENIED), || {
                Ok(created())
            })
        };
        assert!(
            activity_of(denied(), None, Some(UNIX_EPOCH + Duration::from_secs(2)))
                == Activity::Active,
            "a legacy writer that predates the marker is still active"
        );
        assert!(
            activity_of(denied(), None, Some(UNIX_EPOCH)) == Activity::Gone,
            "a process started after marker publication is not its writer"
        );
        assert!(activity_of(denied(), None, None) == Activity::Uncertain);
    }

    #[test]
    fn a_readable_windows_token_for_another_user_does_not_try_the_creation_time() {
        let actual = windows_fingerprint_after_owner(Ok(TokenAccess::Readable(false)), || {
            panic!("a proven foreign owner cannot be the writer")
        });
        assert!(activity_of(actual, Some(LIVE_CREATION), None) == Activity::Gone);
    }
}
