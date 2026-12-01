//! Read-route projections composed in Rust (M3) and screen view models (D7). Each one ports a pure
//! JavaScript composition and refuses every input whose JavaScript meaning it has not proven, so the
//! TS bridge serves its own answer instead (for Home: the page builds its own view). Inputs are what
//! the guarded TS handler already read from its owners; engine facts (`Date.parse`, `toISOString`,
//! `localeCompare`, display-zone clock and day words) come from the shared M3 presentation envelope
//! (`aac_status::read_context`), or, for Home's fed path (R1), from the page's zone and the facts of a fed
//! generation. The specs: the M3 parity corpora, and `tests/spec/views/home` for Home.
// The server's read-route projections. They read `aac-status` (files, the store, the Node
// binding), so the wasm page cannot compile them; the page's half of this crate is `home`'s
// word layer with `js`, `js_json`, `spread` and `decline` under it (feature `server` off).
#[cfg(feature = "server")]
pub mod analytics;
#[cfg(feature = "server")]
pub mod analytics_accounts;
#[cfg(feature = "server")]
pub mod analytics_activity;
#[cfg(feature = "server")]
pub mod analytics_charts;
#[cfg(feature = "server")]
pub mod analytics_focus;
#[cfg(feature = "server")]
pub mod analytics_model_rates;
#[cfg(feature = "server")]
pub mod analytics_owned;
#[cfg(feature = "server")]
pub mod analytics_quota;
#[cfg(feature = "server")]
pub mod analytics_quota_view;
#[cfg(feature = "server")]
pub mod analytics_spark;
#[cfg(feature = "server")]
pub mod analytics_stats;
#[cfg(feature = "server")]
pub mod analytics_time;
#[cfg(feature = "server")]
pub mod analytics_trend;
#[cfg(feature = "server")]
pub mod analytics_usage;
#[cfg(feature = "server")]
pub mod analytics_usage_grids;
#[cfg(feature = "server")]
pub mod analytics_usage_head;
#[cfg(feature = "server")]
pub mod analytics_usage_included;
#[cfg(feature = "server")]
pub mod analytics_usage_models;
#[cfg(feature = "server")]
pub mod analytics_usage_providers;
#[cfg(feature = "server")]
pub mod analytics_usage_sessions;
#[cfg(feature = "server")]
pub mod analytics_usage_tokens;
#[cfg(feature = "server")]
pub mod analytics_usage_trend;
#[cfg(feature = "server")]
pub mod analytics_usage_view;
#[cfg(feature = "server")]
pub mod analytics_view;
#[cfg(feature = "server")]
pub mod antigravity;
#[cfg(feature = "server")]
pub mod claude_desktop;
pub mod claude_open;
#[cfg(feature = "server")]
pub mod codex_profiles;
pub mod decline;
pub mod home;
pub mod js;
pub mod js_json;
#[cfg(feature = "server")]
pub mod logins;
#[cfg(feature = "server")]
pub mod pricing;
#[cfg(feature = "server")]
pub mod registry;
pub mod spread;
