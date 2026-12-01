//! Read-route projections composed in Rust (M3) and screen view models (D7). Each one ports a pure
//! JavaScript composition and refuses every input whose JavaScript meaning it has not proven, so the
//! TS bridge serves its own answer instead (for Home: the page builds its own view). Inputs are what
//! the guarded TS handler already read from its owners; engine facts (`Date.parse`, `toISOString`,
//! `localeCompare`, display-zone clock and day words) come from the shared M3 presentation envelope
//! (`aac_status::read_context`), or, for Home's fed path (R1), from the page's zone and the facts of a fed
//! generation. The specs: the M3 parity corpora, and `tests/spec/views/home` for Home.
pub mod analytics;
pub mod analytics_accounts;
pub mod analytics_activity;
pub mod analytics_charts;
pub mod analytics_focus;
pub mod analytics_model_rates;
pub mod analytics_owned;
pub mod analytics_quota;
pub mod analytics_quota_view;
pub mod analytics_spark;
pub mod analytics_stats;
pub mod analytics_time;
pub mod analytics_trend;
pub mod analytics_usage;
pub mod analytics_usage_grids;
pub mod analytics_usage_included;
pub mod analytics_usage_head;
pub mod analytics_usage_models;
pub mod analytics_usage_providers;
pub mod analytics_usage_sessions;
pub mod analytics_usage_tokens;
pub mod analytics_usage_trend;
pub mod analytics_usage_view;
pub mod analytics_view;
#[cfg(feature = "server")]
pub mod antigravity;
pub mod claude_desktop;
pub mod codex_profiles;
pub mod decline;
pub mod home;
pub mod js;
pub mod js_json;
pub mod logins;
pub mod pricing;
pub mod registry;
pub mod spread;
