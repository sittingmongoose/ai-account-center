//! Runtime tuning for the host agent's global `mimalloc` allocator (R4).
//!
//! `aac-agent` uses `mimalloc::MiMalloc` as its `#[global_allocator]` so transient
//! scan allocations are purged back to the OS immediately instead of remaining pinned
//! as RSS in allocator arenas.

use core::ffi::{c_int, c_long};

const _: () = {
    let _ = core::mem::size_of::<mimalloc::MiMalloc>();
};

const MI_OPTION_VERBOSE: c_int = 2;
const MI_OPTION_EAGER_COMMIT: c_int = 3;
const MI_OPTION_ARENA_EAGER_COMMIT: c_int = 4;
const MI_OPTION_PURGE_DECOMMITS: c_int = 5;
const MI_OPTION_PURGE_DELAY: c_int = 15;
const MI_OPTION_GENERIC_COLLECT: c_int = 34;
const MI_OPTION_PAGE_RECLAIM_ON_FREE: c_int = 35;
const MI_OPTION_PAGE_FULL_RETAIN: c_int = 36;
const MI_OPTION_ALLOW_THP: c_int = 43;

/// Tuned `purge_delay` (ms): purge freed pages back to the OS immediately.
pub const TUNED_PURGE_DELAY_MS: c_long = 0;
/// Tuned `eager_commit` / `arena_eager_commit`: disable eager commit (`0`).
pub const TUNED_EAGER_COMMIT: c_long = 0;
/// Tuned `purge_decommits`: decommit purged pages (`1`).
pub const TUNED_PURGE_DECOMMITS: c_long = 1;
/// Tuned `generic_collect`: collect thread heaps every `500` generic allocation calls.
pub const TUNED_GENERIC_COLLECT: c_long = 500;
/// Tuned `page_reclaim_on_free`: reclaim abandoned pages across thread heaps on free.
pub const TUNED_PAGE_RECLAIM_ON_FREE: c_long = 1;
/// Tuned `page_full_retain`: retain no full small pages per size class.
pub const TUNED_PAGE_FULL_RETAIN: c_long = 0;
/// Tuned `allow_thp`: disable transparent huge pages for the process.
pub const TUNED_ALLOW_THP: c_long = 0;
/// Tuned Linux glibc `M_MMAP_THRESHOLD` (`128 KiB`): keep large C buffers on `mmap`/`munmap`.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub const TUNED_GLIBC_MMAP_THRESHOLD_BYTES: c_int = 128 * 1024;
/// Tuned Linux glibc `M_ARENA_MAX` (`2`): bound per-thread C allocator arenas.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub const TUNED_GLIBC_ARENA_MAX: c_int = 2;

#[allow(unsafe_code)]
unsafe extern "C" {
    fn mi_option_get(option: c_int) -> c_long;
    fn mi_option_set(option: c_int, value: c_long);
    fn mi_option_is_enabled(option: c_int) -> bool;
    fn mi_options_print();
}

/// Apply the tuned mimalloc options at process startup before spawning any worker threads.
#[allow(unsafe_code)]
pub fn tune_mimalloc() {
    unsafe {
        mi_option_set(MI_OPTION_EAGER_COMMIT, TUNED_EAGER_COMMIT);
        mi_option_set(MI_OPTION_ARENA_EAGER_COMMIT, TUNED_EAGER_COMMIT);
        mi_option_set(MI_OPTION_PURGE_DECOMMITS, TUNED_PURGE_DECOMMITS);
        mi_option_set(MI_OPTION_PURGE_DELAY, TUNED_PURGE_DELAY_MS);
        mi_option_set(MI_OPTION_GENERIC_COLLECT, TUNED_GENERIC_COLLECT);
        mi_option_set(MI_OPTION_PAGE_RECLAIM_ON_FREE, TUNED_PAGE_RECLAIM_ON_FREE);
        mi_option_set(MI_OPTION_PAGE_FULL_RETAIN, TUNED_PAGE_FULL_RETAIN);
        mi_option_set(MI_OPTION_ALLOW_THP, TUNED_ALLOW_THP);
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        {
            let _ = libc::mallopt(libc::M_MMAP_THRESHOLD, TUNED_GLIBC_MMAP_THRESHOLD_BYTES);
            let _ = libc::mallopt(libc::M_ARENA_MAX, TUNED_GLIBC_ARENA_MAX);
        }
        if mi_option_is_enabled(MI_OPTION_VERBOSE) {
            mi_options_print();
        }
    }
}

/// Scope that disables transparent huge pages on the scan worker thread and restores it on drop.
#[cfg(target_os = "linux")]
pub struct ScanThpGuard {
    changed: bool,
}

#[cfg(target_os = "linux")]
impl Drop for ScanThpGuard {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        if self.changed {
            unsafe {
                let _ = libc::prctl(libc::PR_SET_THP_DISABLE, 0, 0, 0, 0);
            }
        }
    }
}

/// Disable transparent huge pages for the current scan request only.
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
pub fn disable_thp_for_scan() -> ScanThpGuard {
    unsafe {
        let previous = libc::prctl(libc::PR_GET_THP_DISABLE, 0, 0, 0, 0) == 1;
        let changed = !previous && libc::prctl(libc::PR_SET_THP_DISABLE, 1, 0, 0, 0) == 0;
        ScanThpGuard { changed }
    }
}

/// Snapshot of the tuned mimalloc runtime option values reported by `mi_option_get`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TunedOptions {
    /// Legacy segment eager-commit setting (`mi_option_eager_commit` / `deprecated_eager_commit`).
    pub eager_commit: c_long,
    /// Arena eager-commit setting (`mi_option_arena_eager_commit`).
    pub arena_eager_commit: c_long,
    /// Whether purges decommit pages (`mi_option_purge_decommits`).
    pub purge_decommits: c_long,
    /// Delay in milliseconds before purging freed pages (`mi_option_purge_delay`).
    pub purge_delay: c_long,
    /// Generic allocation interval between thread-heap collections (`mi_option_generic_collect`).
    pub generic_collect: c_long,
    /// Cross-thread abandoned-page reclaim mode (`mi_option_page_reclaim_on_free`).
    pub page_reclaim_on_free: c_long,
    /// Retained full small pages per size class (`mi_option_page_full_retain`).
    pub page_full_retain: c_long,
    /// Whether transparent huge pages are allowed (`mi_option_allow_thp`).
    pub allow_thp: c_long,
}

/// Read back the current runtime values of the tuned mimalloc options.
#[allow(unsafe_code)]
pub fn current_options() -> TunedOptions {
    unsafe {
        TunedOptions {
            eager_commit: mi_option_get(MI_OPTION_EAGER_COMMIT),
            arena_eager_commit: mi_option_get(MI_OPTION_ARENA_EAGER_COMMIT),
            purge_decommits: mi_option_get(MI_OPTION_PURGE_DECOMMITS),
            purge_delay: mi_option_get(MI_OPTION_PURGE_DELAY),
            generic_collect: mi_option_get(MI_OPTION_GENERIC_COLLECT),
            page_reclaim_on_free: mi_option_get(MI_OPTION_PAGE_RECLAIM_ON_FREE),
            page_full_retain: mi_option_get(MI_OPTION_PAGE_FULL_RETAIN),
            allow_thp: mi_option_get(MI_OPTION_ALLOW_THP),
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    fn thp_enabled() -> u8 {
        std::fs::read_to_string("/proc/self/status")
            .unwrap()
            .lines()
            .find_map(|line| line.strip_prefix("THP_enabled:")?.trim().parse().ok())
            .unwrap()
    }

    #[test]
    fn scan_thp_guard_disables_and_restores() {
        let before = thp_enabled();
        let guard = disable_thp_for_scan();
        assert_eq!(thp_enabled(), 0);
        drop(guard);
        assert_eq!(thp_enabled(), before);
    }
}
