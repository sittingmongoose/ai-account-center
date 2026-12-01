//! Presentation facts shared by the server's view composers and the Leptos page.
//!
//! The module moved out of `aac-status` unchanged: `aac-status` depends on `aac-files`,
//! `rusqlite` and the Node binding, so the wasm32 page cannot reach it, while the page needs
//! the same admitted JavaScript date, collation and lookup facts the server's byte-parity
//! tests prove. `aac-status` re-exports [`read_context`] at its own path, so every reader of
//! `aac_status::read_context` keeps working and there is one copy of the facts, not two.
#![allow(missing_docs)]

pub mod read_context;
