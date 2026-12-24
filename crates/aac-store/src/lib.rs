#![allow(clippy::type_complexity)]

pub mod activity;
pub mod analytics_cache;
pub mod capture;
pub mod claude_copies;
pub mod collect;
pub mod contract;
pub mod db;
pub mod engine;
pub mod error;
pub mod event;
pub mod frame;
pub mod fsx;
mod gate;
pub mod kimi_history;
pub mod legacy;
pub mod log;
pub mod logins;
pub mod msgpack;
pub mod observe;
pub mod ops;
pub mod pack;
pub mod read_status;
pub mod report;
pub mod run_identity;
pub mod run_schema;
pub mod runs;
pub mod sampler;
pub mod scan_row;
pub mod scoreboard_agg;
pub mod scoreboard_inputs;
#[path = "../../../native/shared/secret_policy.rs"]
pub mod secret_policy;
pub use secret_policy as report_secret;
pub mod secret;
pub mod storage_health;
pub mod usage;

pub const BINDING_VERSION: u32 = 2;

pub fn build_identity() -> serde_json::Value {
    serde_json::json!({
        "commit": env!("AAC_BUILD_COMMIT"),
        "storeSchema": db::STORE_SCHEMA_VERSION,
        "bindingVersion": BINDING_VERSION,
    })
}

#[path = "../../../native/shared/run_corrections.rs"]
pub mod run_corrections;
