//! Small shared contracts: validated identifiers, honest readings and bounded, scrubbed failures.

pub mod claude_purge;
mod failure;
mod ids;
mod json;
pub mod signin;
pub mod usage_words;
mod wire;

#[allow(dead_code, clippy::unwrap_used)]
#[rustfmt::skip]
#[path = "../../../native/shared/secret_policy.rs"]
mod secret_policy;

pub use failure::{Cause, Failure, Reading, Retry, Scrubbed, UtcMs, scrub, scrub_usage_email};
pub use ids::{
    AccountKey, ComputerId, EventId, ProviderId, SessionHash, SessionKey, ToolId, sha256_hex,
};
pub use json::{bounded_json, bounded_read};
pub use wire::{WireWord, wire_word, wire_words};
