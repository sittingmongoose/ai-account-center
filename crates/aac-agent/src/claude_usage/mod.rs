pub(crate) mod desktop;
pub(crate) mod host;
pub(crate) mod http;
pub(crate) mod keychain;
pub(crate) mod keychain_bridge;
pub(crate) mod normalize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Unavailable {
    pub status: &'static str,
    pub retry_after: Option<i64>,
}
impl Unavailable {
    pub(crate) const fn new(status: &'static str) -> Self {
        Self {
            status,
            retry_after: None,
        }
    }
}

pub(crate) fn now_ms() -> i64 {
    aac_core::UtcMs::now().map(|t| t.get() as i64).unwrap_or(0)
}

#[cfg(test)]
thread_local! {
    pub(crate) static TEST_HOME: std::cell::RefCell<Option<std::path::PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

pub(crate) fn home() -> std::path::PathBuf {
    #[cfg(test)]
    if let Some(dir) = TEST_HOME.with(|h| h.borrow().clone()) {
        return dir;
    }
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(std::path::PathBuf::from)
        .unwrap_or_default()
}
