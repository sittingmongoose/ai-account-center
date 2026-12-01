//! Ownership and readiness of the Codex app server launched by the Linux updater.

#[cfg(target_os = "linux")]
mod native;
#[cfg(target_os = "linux")]
mod ownership;
#[cfg(target_os = "linux")]
pub(crate) use native::{Native, Started};

/// The restart obligations recorded by the update bridge.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct RestartPlan {
    pub(crate) daemon: bool,
    pub(crate) desktops: usize,
}

/// Identity of the app server whose Unix socket was checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Identity {
    pub(crate) pid: u32,
    pub(crate) start_time: String,
}

/// Sanitized runtime result. Process state and environment never enter errors.
#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Error {
    Busy,
    RestartFailed,
}

#[cfg(target_os = "linux")]
type Result<T> = std::result::Result<T, Error>;
