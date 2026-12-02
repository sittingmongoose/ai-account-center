//! The dashboard's service worker (DESIGN-MOBILE.md 6.5): offline and fast start.
//!
//! `policy` holds every rule the worker applies (routing, what may be stored, the offline fallbacks, what a new
//! build's copy must look like) and is proven natively.

pub mod policy;
