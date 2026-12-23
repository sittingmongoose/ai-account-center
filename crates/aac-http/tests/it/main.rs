#![doc = "The aac-http integration test suite."]

mod account_reads;
mod allocator;
mod app_updates;
mod boot_files;
mod config_settings_routes;
mod contract_edge_and_hub;
mod dashboard_log;
mod g4_parity;
mod install_gate;
mod kimi_history;
mod lifecycle;
mod lifecycle_queue;
mod native_collection;
mod native_public_collection;
mod one_hop_compression_304;
mod private_root_mode;
mod profile_reads;
mod public_auth_endpoints;
mod read_numbers;
mod reset_http_invariants;
mod scoreboard_memory;
mod socket;
#[cfg(unix)]
#[path = "../support/socket_write.rs"]
mod socket_write;
mod status_produce_bytes;
mod store_host;
#[cfg(unix)]
#[path = "../support/private_root.rs"]
mod support;
mod usage_cli;
