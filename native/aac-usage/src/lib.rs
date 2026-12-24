mod clock;
pub mod collector;
pub mod discover;
mod evidence;
pub use evidence::{TOMBSTONE_HEAD, kind_folder};
pub mod fsx;
pub mod ledger;
pub mod prior;
pub mod protocol;
pub mod read;
mod scan_index;
#[cfg(feature = "test-seams")]
pub use crate::scan_index::seam as book_seam;
pub mod seal;
mod sealed_bin;
#[cfg(feature = "tree-fixture")]
pub mod tree_fixture;
pub mod util;

use std::path::PathBuf;

#[cfg(feature = "test-seams")]
pub fn exclusive() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(feature = "fixture-clock")]
pub fn fixture_clock() -> impl Drop {
    clock::VirtualClock::install()
}

#[cfg(feature = "fixture-clock")]
pub fn with_fixture_clock<T>(run: impl FnOnce() -> T) -> T {
    let _clock = fixture_clock();
    run()
}

#[cfg(feature = "fixture-clock")]
pub fn fixture_clock_now() -> std::time::Instant {
    clock::now()
}

#[cfg(feature = "fixture-clock")]
pub fn advance_fixture_clock(by: std::time::Duration) {
    clock::advance(by);
}

#[cfg(feature = "fixture-clock")]
pub fn set_fixture_unix_ns(unix_ns: i128) {
    clock::set_unix_ns(unix_ns);
}

pub fn home_dir(env: &discover::Env) -> Option<PathBuf> {
    if cfg!(windows) {
        if let Some(profile) = env.get("USERPROFILE").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(profile));
        }
        match (env.get("HOMEDRIVE"), env.get("HOMEPATH")) {
            (Some(drive), Some(path)) => Some(PathBuf::from(format!("{drive}{path}"))),
            _ => None,
        }
    } else {
        env.get("HOME").filter(|v| !v.is_empty()).map(PathBuf::from)
    }
}

pub fn lower_priority() {
    #[cfg(unix)]
    unsafe {
        libc::nice(10);
    }
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn setiopolicy_np(iotype: i32, scope: i32, policy: i32) -> i32;
        }
        unsafe {
            setiopolicy_np(0, 0, 4);
        }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{
            BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, PROCESS_MODE_BACKGROUND_BEGIN, SetPriorityClass,
        };
        unsafe {
            let process = GetCurrentProcess();
            SetPriorityClass(process, BELOW_NORMAL_PRIORITY_CLASS);
            SetPriorityClass(process, PROCESS_MODE_BACKGROUND_BEGIN);
        }
    }
}
