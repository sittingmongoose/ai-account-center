//! The dashboard's service worker (DESIGN-MOBILE.md 6.5): offline and fast start.
//!
//! `policy` holds every rule and is proven natively. In the browser, `worker` runs those rules against fetch and
//! CacheStorage; the build compiles it with wasm-pack (`--target no-modules`), inlines the module into
//! `sw-runtime.js` (a worker must decide synchronously, during its first fetch, which requests it answers, so the
//! module cannot be fetched) and `web-dashboard/public/sw.js` only loads it: a service worker must start from a script.

pub mod policy;

#[cfg(target_arch = "wasm32")]
mod worker;
