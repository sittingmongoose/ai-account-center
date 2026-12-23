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
    pub(crate) install_id: Option<String>,
    pub(crate) boot_instance: Option<String>,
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

#[cfg(test)]
pub(crate) const TEST_INSTALLATION_SECRET: &str = "9a8b7c6d5e4f30211203f4e5d6c7b8a9";

#[cfg(test)]
pub(crate) const TEST_BOOT_INSTANCE: &str =
    "5c4b3a291807f6e5d4c3b2a1908f7e6d5c4b3a291807f6e5d4c3b2a1908f7e6d";

const MACHINE_ID_KEY: &[u8] = b"ai-account-center/session-owner/machine-id/v1\0";
const INSTALLATION_ID_KEY: &[u8] = b"ai-account-center/session-owner/installation-id/v1\0";
const BOOT_INSTANCE_KEY: &[u8] = b"ai-account-center/session-owner/boot-instance/v1\0";
const BOOT_NONCE_KEY: &[u8] = b"ai-account-center/session-owner/boot-nonce/v1\0";
const INSTALLATION_ID_FILE: &str = "installation-id";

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

fn keyed_digest(key: &[u8], parts: &[&[u8]]) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write;
    let mut digest = Sha256::new();
    digest.update(key);
    for part in parts {
        digest.update(part);
        digest.update([0u8]);
    }
    digest
        .finalize()
        .iter()
        .fold(String::with_capacity(64), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        })
}

pub(crate) fn hash_installation_id(raw: &str) -> String {
    keyed_digest(INSTALLATION_ID_KEY, &[raw.as_bytes()])
}

fn hash_boot_instance(platform_boot: &str, pid_namespace: Option<&str>, nonce: &str) -> String {
    keyed_digest(
        BOOT_INSTANCE_KEY,
        &[
            platform_boot.as_bytes(),
            pid_namespace.unwrap_or_default().as_bytes(),
            nonce.as_bytes(),
        ],
    )
}

fn boot_nonce_key(platform_boot: &str, pid_namespace: Option<&str>) -> String {
    keyed_digest(
        BOOT_NONCE_KEY,
        &[
            platform_boot.as_bytes(),
            pid_namespace.unwrap_or_default().as_bytes(),
        ],
    )
}

pub(crate) fn is_identity_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(crate) fn is_machine_id(value: &str) -> bool {
    is_identity_digest(value)
}

/// This installation's lasting identity (a random per-installation secret, keyed and
/// hashed so the raw value is never written); none when unreadable or unwritable.
pub fn installation_id() -> Option<String> {
    #[cfg(test)]
    if let Some(proof) = test_proof() {
        return proof.install_id;
    }
    installation_id_source().map(|raw| hash_installation_id(&raw))
}

#[cfg(test)]
fn installation_id_source() -> Option<String> {
    Some(TEST_INSTALLATION_SECRET.to_owned())
}

#[cfg(not(test))]
fn installation_id_source() -> Option<String> {
    state_identity_directory().and_then(|dir| installation_secret_at(&dir))
}

/// This boot's identity: the platform boot identity, the Linux pid namespace and a
/// per-boot random nonce, keyed and hashed; none when any part is unavailable.
pub fn boot_instance() -> Option<String> {
    #[cfg(test)]
    if let Some(proof) = test_proof() {
        return proof.boot_instance;
    }
    #[cfg(test)]
    return Some(TEST_BOOT_INSTANCE.to_owned());
    #[cfg(not(test))]
    boot_instance_source()
}

fn installation_secret_at(dir: &std::path::Path) -> Option<String> {
    let path = dir.join(INSTALLATION_ID_FILE);
    if let Some(secret) = read_hex_secret(&path, 32) {
        return Some(secret);
    }
    let secret = random_hex(32)?;
    store_secret_noclobber(dir, &path, &secret, 32)
}

#[cfg(not(test))]
fn state_identity_directory() -> Option<std::path::PathBuf> {
    let dir = user_state_root()?.join("ai-account-center");
    ensure_private_directory(&dir)?;
    Some(dir)
}

#[cfg(all(not(test), unix, not(target_os = "macos")))]
fn user_state_root() -> Option<std::path::PathBuf> {
    if let Some(state) = std::env::var_os("XDG_STATE_HOME").filter(|value| !value.is_empty()) {
        return Some(std::path::PathBuf::from(state));
    }
    std::env::home_dir().map(|home| home.join(".local").join("state"))
}

#[cfg(all(not(test), target_os = "macos"))]
fn user_state_root() -> Option<std::path::PathBuf> {
    std::env::home_dir().map(|home| home.join("Library").join("Application Support"))
}

#[cfg(all(not(test), windows))]
fn user_state_root() -> Option<std::path::PathBuf> {
    if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|value| !value.is_empty()) {
        return Some(std::path::PathBuf::from(local));
    }
    std::env::home_dir().map(|home| home.join("AppData").join("Local"))
}

#[cfg(all(not(test), not(any(unix, windows))))]
fn user_state_root() -> Option<std::path::PathBuf> {
    None
}

#[cfg(all(not(test), unix))]
fn user_runtime_directory() -> Option<std::path::PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let dir = match std::env::var_os("XDG_RUNTIME_DIR").filter(|value| !value.is_empty()) {
        Some(root) => std::path::PathBuf::from(root).join("ai-account-center"),
        None => std::env::temp_dir().join(format!("ai-account-center-{}", effective_uid())),
    };
    ensure_private_directory(&dir)?;
    let metadata = std::fs::symlink_metadata(&dir).ok()?;
    (metadata.is_dir() && metadata.uid() == effective_uid()).then_some(dir)
}

#[cfg(all(not(test), unix))]
#[allow(unsafe_code)]
fn effective_uid() -> u32 {
    unsafe { libc::geteuid() }
}

#[cfg(all(not(test), windows))]
fn user_runtime_directory() -> Option<std::path::PathBuf> {
    let dir = std::env::temp_dir().join("ai-account-center");
    ensure_private_directory(&dir)?;
    Some(dir)
}

#[cfg(all(not(test), not(any(unix, windows))))]
fn user_runtime_directory() -> Option<std::path::PathBuf> {
    None
}

#[cfg(not(test))]
fn ensure_private_directory(path: &std::path::Path) -> Option<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        match builder.create(path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return None,
        }
    }
    #[cfg(not(unix))]
    {
        if let Err(error) = std::fs::create_dir_all(path)
            && error.kind() != std::io::ErrorKind::AlreadyExists
        {
            return None;
        }
    }
    let metadata = std::fs::symlink_metadata(path).ok()?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return None;
    }
    #[cfg(windows)]
    if crate::windows_reparse_point(&metadata) {
        return None;
    }
    Some(())
}

fn random_hex(bytes: usize) -> Option<String> {
    use std::fmt::Write;
    let mut raw = vec![0u8; bytes];
    getrandom::fill(&mut raw).ok()?;
    let mut text = String::with_capacity(bytes * 2);
    for byte in raw {
        let _ = write!(text, "{byte:02x}");
    }
    Some(text)
}

fn read_hex_secret(path: &std::path::Path, bytes: usize) -> Option<String> {
    let metadata = std::fs::symlink_metadata(path).ok()?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    let text = text.trim();
    (text.len() == bytes * 2
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && text.bytes().any(|byte| byte != b'0'))
    .then(|| text.to_owned())
}

fn store_secret_noclobber(
    dir: &std::path::Path,
    path: &std::path::Path,
    value: &str,
    bytes: usize,
) -> Option<String> {
    use std::io::Write;
    let mut pending = tempfile::Builder::new()
        .prefix(".aac-identity-")
        .tempfile_in(dir)
        .ok()?;
    pending.write_all(value.as_bytes()).ok()?;
    pending.write_all(b"\n").ok()?;
    pending.as_file().sync_all().ok()?;
    match pending.persist_noclobber(path) {
        Ok(_) => Some(value.to_owned()),
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
            read_hex_secret(path, bytes)
        }
        Err(_) => None,
    }
}

fn boot_nonce_at(dir: &std::path::Path, key: &str) -> Option<String> {
    let path = dir.join(format!("boot-{key}.nonce"));
    if let Some(nonce) = read_hex_secret(&path, 32) {
        return Some(nonce);
    }
    let nonce = random_hex(32)?;
    store_secret_noclobber(dir, &path, &nonce, 32)
}

#[cfg(not(test))]
fn boot_instance_source() -> Option<String> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let platform_boot = boot_id()?;
    #[cfg(windows)]
    let platform_boot = boot_count()?.to_string();
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    let platform_boot = None::<String>;
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    {
        let pid_namespace = read_pid_namespace();
        let key = boot_nonce_key(&platform_boot, pid_namespace.as_deref());
        let dir = user_runtime_directory()?;
        let nonce = boot_nonce_at(&dir, &key)?;
        Some(hash_boot_instance(
            &platform_boot,
            pid_namespace.as_deref(),
            &nonce,
        ))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    None
}

#[cfg(all(not(test), target_os = "linux"))]
fn read_pid_namespace() -> Option<String> {
    let link = std::fs::read_link("/proc/self/ns/pid").ok()?;
    normalize_pid_namespace(link.to_str()?)
}

#[cfg(all(not(test), not(target_os = "linux")))]
fn read_pid_namespace() -> Option<String> {
    None
}

#[cfg(any(test, target_os = "linux"))]
pub(crate) fn normalize_pid_namespace(value: &str) -> Option<String> {
    let inner = value.strip_prefix("pid:[")?.strip_suffix(']')?;
    (!inner.is_empty()
        && inner.bytes().all(|byte| byte.is_ascii_digit())
        && inner.bytes().any(|byte| byte != b'0'))
    .then(|| format!("pid:[{inner}]"))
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
        assert!(is_identity_digest(&hashed));
        assert!(!hashed.contains(TEST_MACHINE_ID));
        assert_eq!(hashed, hash_machine_id(TEST_MACHINE_ID));
        assert_ne!(hashed, hash_machine_id("8796a5b4c3d2e1f00f1e2d3c4b5a6978"));
        assert!(!is_identity_digest(TEST_MACHINE_ID));
        assert!(!is_identity_digest(&hashed.to_ascii_uppercase()));
    }

    #[test]
    fn installation_identity_is_created_once_and_differs_between_installations() {
        let first_dir = tempfile::tempdir().expect("first install directory");
        let second_dir = tempfile::tempdir().expect("second install directory");
        let first = installation_secret_at(first_dir.path()).expect("install secret");
        let again = installation_secret_at(first_dir.path()).expect("kept install secret");
        let second = installation_secret_at(second_dir.path()).expect("other install secret");
        assert_eq!(first, again);
        assert_ne!(first, second);
        assert!(is_identity_digest(&first), "raw secret is 64 hex digits");
        assert!(is_identity_digest(&hash_installation_id(&first)));
        assert_ne!(hash_installation_id(&first), hash_installation_id(&second));
        assert_ne!(hash_installation_id(&first), first);
    }

    #[test]
    fn boot_nonce_is_shared_within_a_boot_directory_and_differs_between_installations() {
        let first_dir = tempfile::tempdir().expect("first runtime directory");
        let second_dir = tempfile::tempdir().expect("second runtime directory");
        let key = boot_nonce_key("boot-one", Some("pid:[4026531836]"));
        let first = boot_nonce_at(first_dir.path(), &key).expect("first nonce");
        let again = boot_nonce_at(first_dir.path(), &key).expect("kept nonce");
        let other_boot = boot_nonce_at(
            first_dir.path(),
            &boot_nonce_key("boot-two", Some("pid:[4026531836]")),
        )
        .expect("other boot nonce");
        let other_container = boot_nonce_at(
            first_dir.path(),
            &boot_nonce_key("boot-one", Some("pid:[4026531837]")),
        )
        .expect("other namespace nonce");
        let other_installation =
            boot_nonce_at(second_dir.path(), &key).expect("other installation nonce");
        assert_eq!(first, again);
        assert_ne!(first, other_boot);
        assert_ne!(first, other_container);
        assert_ne!(first, other_installation);
    }

    #[test]
    fn boot_instance_binds_the_boot_the_pid_namespace_and_the_nonce() {
        let base = hash_boot_instance(
            "boot-one",
            Some("pid:[4026531836]"),
            "1111111111111111111111111111111111111111111111111111111111111111",
        );
        assert!(is_identity_digest(&base));
        assert_eq!(
            base,
            hash_boot_instance(
                "boot-one",
                Some("pid:[4026531836]"),
                "1111111111111111111111111111111111111111111111111111111111111111",
            )
        );
        assert_ne!(
            base,
            hash_boot_instance(
                "boot-one",
                Some("pid:[4026531837]"),
                "1111111111111111111111111111111111111111111111111111111111111111",
            )
        );
        assert_ne!(
            base,
            hash_boot_instance(
                "boot-two",
                Some("pid:[4026531836]"),
                "1111111111111111111111111111111111111111111111111111111111111111",
            )
        );
        assert_ne!(
            base,
            hash_boot_instance(
                "boot-one",
                Some("pid:[4026531836]"),
                "2222222222222222222222222222222222222222222222222222222222222222",
            )
        );
        assert_ne!(
            base,
            hash_boot_instance(
                "boot-one",
                None,
                "1111111111111111111111111111111111111111111111111111111111111111",
            )
        );
    }

    #[test]
    fn pid_namespaces_normalize_to_the_kernel_namespace_handle() {
        for (raw, expected) in [
            ("pid:[4026531836]", Some("pid:[4026531836]")),
            ("pid:[1]", Some("pid:[1]")),
            ("pid:[]", None),
            ("pid:[0]", None),
            ("pid:[not-digits]", None),
            ("net:[4026531836]", None),
            ("4026531836", None),
        ] {
            assert_eq!(normalize_pid_namespace(raw).as_deref(), expected, "{raw:?}");
        }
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
