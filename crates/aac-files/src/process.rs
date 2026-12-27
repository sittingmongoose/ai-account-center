//! Process identity used to reclaim legacy private-file claims. Unknown identity and
//! denied liveness probes are treated as occupied.

/// Returns true only when the OS confirms that a valid PID is gone.
#[allow(unsafe_code)]
pub fn is_dead(pid: u32) -> bool {
    if pid == 0 || i32::try_from(pid).is_err() {
        return false;
    }
    #[cfg(unix)]
    {
        let result = unsafe { libc::kill(pid as libc::pid_t, 0) };
        result == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::{
            Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, WAIT_OBJECT_0},
            System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
        };
        let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        if process.is_null() {
            return std::io::Error::last_os_error().raw_os_error()
                == Some(ERROR_INVALID_PARAMETER as i32);
        }
        let result = unsafe { WaitForSingleObject(process, 0) };
        unsafe { CloseHandle(process) };
        result == WAIT_OBJECT_0
    }
    #[cfg(not(any(unix, windows)))]
    false
}

/// The programs whose process group is `pgid`, where `/proc` lists them. `None` on a computer
/// that cannot list processes, so a caller never takes an empty answer for proof.
#[cfg(target_os = "linux")]
pub fn group_members(pgid: u32) -> Option<Vec<u32>> {
    let mut members = Vec::new();
    for entry in std::fs::read_dir("/proc").ok()?.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse().ok())
        else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        let Some((_, rest)) = stat.rsplit_once(')') else {
            continue;
        };
        let mut fields = rest.split_whitespace();
        let _state = fields.next();
        let _parent = fields.next();
        let Some(group) = fields.next().and_then(|field| field.parse::<u32>().ok()) else {
            continue;
        };
        let ended = rest
            .split_whitespace()
            .next()
            .is_some_and(|state| matches!(state, "Z" | "X" | "x"));
        if group == pgid && !ended {
            members.push(pid);
        }
    }
    Some(members)
}

/// The same list where the platform keeps no `/proc`: no programs can be proven.
#[cfg(not(target_os = "linux"))]
pub fn group_members(_pgid: u32) -> Option<Vec<u32>> {
    None
}

/// Whether this program names, in its own environment or its own command line, a path below `root`
/// whose last part ends with `-job`: the home a sign-in of this job was staged in, such as
/// `agy-signin/<account>-<job>`, `codex-signin/<account>-<job>` or
/// `codex-instances/.staging-<job>`. Another job's home in the same folder does not count.
/// False where the platform keeps no `/proc`.
#[cfg(target_os = "linux")]
pub fn names_home_of(pid: u32, root: &std::path::Path, job: &str) -> bool {
    if job.is_empty() {
        return false;
    }
    names_below(pid, root, |name| name.ends_with(format!("-{job}").as_str()))
}

/// Whether this program names, in its own environment or its own command line, a path below
/// `root` at all: the folder a program of ours was staged in, whatever its last part is called.
/// False where the platform keeps no `/proc`.
#[cfg(target_os = "linux")]
pub fn names_path_below(pid: u32, root: &std::path::Path) -> bool {
    names_below(pid, root, |_| true)
}

/// The same question where the platform keeps no `/proc`: nothing can be proven.
#[cfg(not(target_os = "linux"))]
pub fn names_path_below(_pid: u32, _root: &std::path::Path) -> bool {
    false
}

#[cfg(target_os = "linux")]
fn names_below(pid: u32, root: &std::path::Path, wanted: impl Fn(&str) -> bool) -> bool {
    let names = |file: &str| {
        std::fs::read(format!("/proc/{pid}/{file}"))
            .unwrap_or_default()
            .split(|byte| *byte == 0)
            .filter_map(|part| std::str::from_utf8(part).ok())
            .any(|part| {
                let value = part.split_once('=').map_or(part, |(_, value)| value);
                [value, part].iter().any(|named| {
                    std::path::Path::new(named)
                        .strip_prefix(root)
                        .is_ok_and(|below| {
                            !below.as_os_str().is_empty()
                                && below.components().any(|component| {
                                    component.as_os_str().to_str().is_some_and(&wanted)
                                })
                        })
                })
            })
    };
    names("environ") || names("cmdline")
}

/// The same question where the platform keeps no `/proc`: nothing can be proven.
#[cfg(not(target_os = "linux"))]
pub fn names_home_of(_pid: u32, _root: &std::path::Path, _job: &str) -> bool {
    false
}

#[cfg(test)]
pub(crate) type BootSource = fn() -> Option<(String, u64)>;

#[cfg(test)]
static TEST_BOOT_SOURCE: std::sync::Mutex<Option<BootSource>> = std::sync::Mutex::new(None);

#[cfg(test)]
pub(crate) fn set_test_boot_source(source: Option<BootSource>) {
    *TEST_BOOT_SOURCE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = source;
}

/// Hostname and boot time in epoch minutes, matching the TS dashboard's owner marker.
pub fn host_boot() -> Option<(String, u64)> {
    host_boot_sample().map(|(host, minute, _)| (host, minute))
}

pub(crate) fn host_boot_sample() -> Option<(String, u64, std::time::SystemTime)> {
    #[cfg(test)]
    if let Some(source) = *TEST_BOOT_SOURCE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
    {
        let (host, minute) = source()?;
        let booted_at = std::time::SystemTime::UNIX_EPOCH
            + std::time::Duration::from_secs(minute.checked_mul(60)?);
        return Some((host, minute, booted_at));
    }
    let booted_ms = boot_ms()?;
    let booted_at = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(booted_ms);
    Some((
        hostname()?,
        booted_ms.checked_add(30_000)? / 60_000,
        booted_at,
    ))
}

#[cfg(test)]
#[derive(Clone)]
pub(crate) struct TestProof {
    pub(crate) boot_id: Option<String>,
    pub(crate) machine_id: Option<String>,
    pub(crate) boot_count: Option<u32>,
}

#[cfg(test)]
static TEST_PROOF: std::sync::Mutex<Option<TestProof>> = std::sync::Mutex::new(None);

#[cfg(test)]
pub(crate) fn set_test_proof(proof: Option<TestProof>) {
    *TEST_PROOF
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = proof;
}

#[cfg(test)]
fn test_proof() -> Option<TestProof> {
    TEST_PROOF
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

#[cfg(test)]
pub(crate) const TEST_MACHINE_ID: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f0";

const MACHINE_ID_KEY: &[u8] = b"ai-account-center/session-owner/machine-id/v1\0";

/// This machine's lasting identity (Linux machine-id, macOS IOPlatformUUID, Windows
/// MachineGuid), keyed and hashed so the raw identity is never written; none when unreadable.
pub fn machine_id() -> Option<String> {
    #[cfg(test)]
    if let Some(proof) = test_proof() {
        return proof.machine_id;
    }
    machine_id_source().map(|raw| hash_machine_id(&raw))
}

#[cfg(test)]
fn machine_id_source() -> Option<String> {
    Some(TEST_MACHINE_ID.to_owned())
}

#[cfg(not(test))]
fn machine_id_source() -> Option<String> {
    read_machine_id()
}

/// This machine's boot counter (Windows KUSER_SHARED_DATA BootId); none elsewhere.
pub fn boot_count() -> Option<u32> {
    #[cfg(test)]
    if let Some(proof) = test_proof() {
        return proof.boot_count;
    }
    read_boot_count()
}

pub(crate) fn hash_machine_id(raw: &str) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write;
    let digest = Sha256::new()
        .chain_update(MACHINE_ID_KEY)
        .chain_update(raw.as_bytes())
        .finalize();
    digest
        .iter()
        .fold(String::with_capacity(64), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        })
}

pub(crate) fn is_machine_id(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(crate) fn normalize_machine_id(value: &str) -> Option<String> {
    let digits = if value.len() == 36 {
        normalize_boot_id(value)?.replace('-', "")
    } else {
        value.to_ascii_lowercase()
    };
    (digits.len() == 32
        && digits.bytes().all(|byte| byte.is_ascii_hexdigit())
        && digits.bytes().any(|byte| byte != b'0'))
    .then_some(digits)
}

#[cfg(target_os = "linux")]
pub(crate) fn read_machine_id() -> Option<String> {
    ["/etc/machine-id", "/var/lib/dbus/machine-id"]
        .into_iter()
        .find_map(|path| {
            use std::io::Read;
            let mut text = String::new();
            std::fs::File::open(path)
                .ok()?
                .take(128)
                .read_to_string(&mut text)
                .ok()?;
            normalize_machine_id(text.trim())
        })
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub(crate) fn read_machine_id() -> Option<String> {
    use std::fmt::Write;
    let mut uuid = [0u8; 16];
    let wait = libc::timespec {
        tv_sec: 1,
        tv_nsec: 0,
    };
    let result = unsafe { libc::gethostuuid(uuid.as_mut_ptr(), &wait) };
    (result == 0).then_some(())?;
    let digits = uuid
        .iter()
        .fold(String::with_capacity(32), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        });
    normalize_machine_id(&digits)
}

#[cfg(windows)]
#[allow(unsafe_code)]
pub(crate) fn read_machine_id() -> Option<String> {
    use windows_sys::Win32::System::Registry::{
        HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY, RegGetValueW,
    };
    let key: Vec<u16> = "SOFTWARE\\Microsoft\\Cryptography"
        .encode_utf16()
        .chain([0])
        .collect();
    let name: Vec<u16> = "MachineGuid".encode_utf16().chain([0]).collect();
    let mut words = [0u16; 64];
    let mut size = u32::try_from(std::mem::size_of_val(&words)).ok()?;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
            std::ptr::null_mut(),
            words.as_mut_ptr().cast(),
            &mut size,
        )
    };
    (status == 0).then_some(())?;
    let len = usize::try_from(size).ok()? / 2;
    let text = String::from_utf16(words.get(..len)?).ok()?;
    normalize_machine_id(text.trim_end_matches('\0').trim())
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub(crate) fn read_machine_id() -> Option<String> {
    None
}

#[cfg(windows)]
const USER_SHARED_DATA: usize = 0x7FFE_0000;

#[cfg(windows)]
#[allow(unsafe_code)]
fn read_boot_count() -> Option<u32> {
    use windows_sys::Wdk::System::SystemServices::KUSER_SHARED_DATA;
    // https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntddk/ns-ntddk-kuser_shared_data
    let field = std::ptr::with_exposed_provenance::<u32>(
        USER_SHARED_DATA + std::mem::offset_of!(KUSER_SHARED_DATA, BootId),
    );
    let count = unsafe { std::ptr::read_volatile(field) };
    (count > 0).then_some(count)
}

#[cfg(not(windows))]
fn read_boot_count() -> Option<u32> {
    None
}

pub(crate) fn normalize_boot_id(value: &str) -> Option<String> {
    let parts = value.split('-');
    if !parts.clone().map(str::len).eq([8, 4, 4, 4, 12])
        || !parts
            .clone()
            .all(|part| part.bytes().all(|byte| byte.is_ascii_hexdigit()))
        || !value.bytes().any(|byte| byte != b'0' && byte != b'-')
    {
        return None;
    }
    Some(value.to_ascii_lowercase())
}

#[cfg(target_os = "linux")]
/// This boot's random identity (Linux boot_id, macOS kern.bootsessionuuid); none elsewhere.
pub fn boot_id() -> Option<String> {
    #[cfg(test)]
    if let Some(proof) = test_proof() {
        return proof.boot_id;
    }
    let value = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    normalize_boot_id(value.trim())
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
/// This boot's random identity (Linux boot_id, macOS kern.bootsessionuuid); none elsewhere.
pub fn boot_id() -> Option<String> {
    #[cfg(test)]
    if let Some(proof) = test_proof() {
        return proof.boot_id;
    }
    let mut value = [0u8; 37];
    let mut len = value.len();
    let result = unsafe {
        libc::sysctlbyname(
            c"kern.bootsessionuuid".as_ptr(),
            value.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if result != 0 {
        return None;
    }
    let value = std::ffi::CStr::from_bytes_with_nul(value.get(..len)?).ok()?;
    normalize_boot_id(value.to_str().ok()?)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
/// This boot's random identity (Linux boot_id, macOS kern.bootsessionuuid); none elsewhere.
pub fn boot_id() -> Option<String> {
    #[cfg(test)]
    if let Some(proof) = test_proof() {
        return proof.boot_id;
    }
    None
}

#[cfg(unix)]
#[allow(unsafe_code)]
/// The local machine hostname reported by the operating system.
pub fn hostname() -> Option<String> {
    let mut bytes = [0u8; 256];
    let result = unsafe { libc::gethostname(bytes.as_mut_ptr().cast(), bytes.len()) };
    if result != 0 {
        return None;
    }
    let end = bytes.iter().position(|&byte| byte == 0)?;
    (end > 0).then_some(())?;
    String::from_utf8(bytes[..end].to_vec()).ok()
}

#[cfg(windows)]
#[allow(unsafe_code)]
/// The local machine hostname reported by the operating system.
pub fn hostname() -> Option<String> {
    use windows_sys::Win32::System::SystemInformation::{
        ComputerNamePhysicalDnsHostname, GetComputerNameExW,
    };
    let mut words = [0u16; 256];
    let mut len = words.len() as u32;
    let ok = unsafe {
        GetComputerNameExW(
            ComputerNamePhysicalDnsHostname,
            words.as_mut_ptr(),
            &mut len,
        )
    };
    (ok != 0).then_some(())?;
    String::from_utf16(words.get(..len as usize)?).ok()
}

#[cfg(not(any(unix, windows)))]
/// The local machine hostname reported by the operating system.
pub fn hostname() -> Option<String> {
    None
}

#[cfg(any(target_os = "linux", windows))]
fn now_ms() -> Option<u64> {
    use std::time::{SystemTime, UNIX_EPOCH};
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_millis(),
    )
    .ok()
}

#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
fn boot_ms() -> Option<u64> {
    let mut uptime = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let result = unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut uptime) };
    (result == 0).then_some(())?;
    let seconds = u64::try_from(uptime.tv_sec).ok()?;
    let millis = u64::try_from(uptime.tv_nsec).ok()? / 1_000_000;
    now_ms()?.checked_sub(seconds.checked_mul(1000)?.checked_add(millis)?)
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
fn boot_ms() -> Option<u64> {
    let mut boot = libc::timeval {
        tv_sec: 0,
        tv_usec: 0,
    };
    let mut len = std::mem::size_of_val(&boot);
    let mut mib = [libc::CTL_KERN, libc::KERN_BOOTTIME];
    let result = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as _,
            std::ptr::from_mut(&mut boot).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    (result == 0 && len == std::mem::size_of_val(&boot)).then_some(())?;
    let seconds = u64::try_from(boot.tv_sec).ok()?;
    let millis = u64::try_from(boot.tv_usec).ok()? / 1000;
    seconds.checked_mul(1000)?.checked_add(millis)
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn boot_ms() -> Option<u64> {
    let uptime = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() };
    now_ms()?.checked_sub(uptime)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn boot_ms() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn own_group() -> u32 {
        let stat = std::fs::read_to_string("/proc/self/stat").expect("this program's stat");
        let rest = stat.rsplit_once(')').expect("a command name").1;
        let mut fields = rest.split_whitespace();
        let _state = fields.next();
        let _parent = fields.next();
        fields
            .next()
            .and_then(|field| field.parse::<u32>().ok())
            .expect("this program's group")
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn r3_m6_fault_a_program_that_ended_is_no_group_member() {
        let group = own_group();
        let mut child = std::process::Command::new("true")
            .spawn()
            .expect("a program that ends at once");
        let ended = child.id();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let members = group_members(group).expect("this computer lists its programs");
        let _ = child.wait();
        assert!(
            members.contains(&std::process::id()),
            "the living program of this group is a member: {members:?}"
        );
        assert!(
            !members.contains(&ended),
            "R3 M6: a program that has ended is still a group member, so a sign-in's group is never ended: {members:?}"
        );
    }

    #[test]
    fn machine_identities_normalize_to_lowercase_digits_and_refuse_placeholders() {
        for (raw, expected) in [
            (
                "0F1E2D3C-4B5A-6978-8796-A5B4C3D2E1F0",
                Some("0f1e2d3c4b5a69788796a5b4c3d2e1f0"),
            ),
            (
                "0f1e2d3c4b5a69788796a5b4c3d2e1f0",
                Some("0f1e2d3c4b5a69788796a5b4c3d2e1f0"),
            ),
            ("uninitialized", None),
            ("", None),
            ("00000000000000000000000000000000", None),
            ("00000000-0000-0000-0000-000000000000", None),
            ("0f1e2d3c4b5a69788796a5b4c3d2e1f", None),
            ("0f1e2d3c4b5a69788796a5b4c3d2e1f00", None),
            ("0f1e2d3c4b5a69788796a5b4c3d2e1fg", None),
            ("{0F1E2D3C-4B5A-6978-8796-A5B4C3D2E1F0}", None),
        ] {
            assert_eq!(normalize_machine_id(raw).as_deref(), expected, "{raw:?}");
        }
    }

    #[test]
    fn the_saved_machine_identity_is_a_keyed_hash_never_the_raw_value() {
        let hashed = hash_machine_id(TEST_MACHINE_ID);
        assert!(is_machine_id(&hashed));
        assert!(!hashed.contains(TEST_MACHINE_ID));
        assert_eq!(hashed, hash_machine_id(TEST_MACHINE_ID));
        assert_ne!(hashed, hash_machine_id("8796a5b4c3d2e1f00f1e2d3c4b5a6978"));
        assert!(!is_machine_id(TEST_MACHINE_ID));
        assert!(!is_machine_id(&hashed.to_ascii_uppercase()));
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    fn this_machine_reports_its_identity_without_privileges() {
        #[cfg(target_os = "linux")]
        assert!(
            ["/etc/machine-id", "/var/lib/dbus/machine-id"]
                .iter()
                .any(|path| std::path::Path::new(path).is_file()),
            "missing machine identity file: /etc/machine-id or /var/lib/dbus/machine-id"
        );
        assert!(
            read_machine_id().is_some(),
            "this machine's identity is readable"
        );
        #[cfg(windows)]
        assert!(
            read_boot_count().is_some(),
            "this machine's boot counter is readable"
        );
    }

    #[test]
    #[cfg(windows)]
    fn the_boot_counter_is_the_shared_data_boot_id_field() {
        use windows_sys::Wdk::System::SystemServices::KUSER_SHARED_DATA;
        assert_eq!(std::mem::offset_of!(KUSER_SHARED_DATA, BootId), 0x2C4);
    }
}
