//! The service worker's routing policy, owned in Rust and written into the page tree.
//!
//! `web-dashboard/public/sw-route.js` is generated, not hand-kept: [`render`] emits one policy table from the
//! constants below and the thin generic reader that applies it. `package_ui` writes the file before it fingerprints
//! the shell, so a policy change always moves the shell build id, and `validate_stamps` refuses a checkout whose
//! generated file no longer matches these constants.
use crate::build::Result;
use regex::Regex;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;

/// The shell hash the build stamps into sw.js.
pub const BUILD_ID_PATTERN: &str = "^[a-f0-9]{12}$";
/// Content-addressed runtime: only `pkg/<buildId>/**` is immutable.
pub const VERSIONED_PKG: &str = "^/pkg/[a-f0-9]{12}/";
/// Never cached or intercepted: APIs, the usage hub, the socket (compared in lower case).
pub const NEVER_CACHED: [&str; 3] = ["^/api(/|$)", "^/v0(/|$)", "^/ws$"];
/// The app frame's own addresses whose one trailing-slash alias canonicalizes offline.
pub const CANONICAL_APP_PAGE: &str = "^/app/(home|analytics|accounts|status|scoreboard)/$";
/// Every `/app` address (case-insensitive), never a dashboard shell.
pub const APP_PAGES: &str = "^/app(/|$)";
/// A navigation waits this long for the network before reading the cache.
pub const NAVIGATION_TIMEOUT_MS: u32 = 3000;
/// The offline fallback answers navigations only when neither network nor cache has the shell.
pub const OFFLINE_STATUS: u16 = 503;
/// The installed app launches here, so every stored page shell is mirrored to it.
pub const START_URL_PATHNAME: &str = "/";
/// The frame page's own addresses in the precache list: they must come back as the page.
pub const PAGE_ADDRESS: &str = "^/(app/[a-z]+)?$";
/// Only this status may be stored.
pub const CACHEABLE_STATUS: u16 = 200;
/// Only plain same-origin responses may be stored.
pub const CACHEABLE_TYPES: [&str; 2] = ["basic", "default"];
/// A response the server marks `no-store` is never written to the cache.
pub const NO_STORE: &str = "(?:^|,)\\s*no-store\\s*(?:,|$)";
/// The cache name prefix for one build.
pub const CACHE_NAME_PREFIX: &str = "aac-shell-";
/// Offline fallback lookup, in order: same URL without the query, the start URL, any cached shell.
pub const SAME_URL_LOOKUP: &str = "same-url-ignore-search";
/// Offline fallback lookup of the cached start URL.
pub const START_URL_LOOKUP: &str = "start-url";
/// Offline fallback lookup of any cached navigation shell.
pub const ANY_SHELL_LOOKUP: &str = "any-navigation-shell";
/// Offline fallback lookup of a `/app` page's canonical trailing-slash-free address.
pub const CANONICAL_LOOKUP: &str = "canonical-app-page";
/// The generated file, relative to the repository root.
pub const PATH: &str = "web-dashboard/public/sw-route.js";

/// How the worker answers a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// The worker does not call `respondWith`.
    Passthrough,
    /// The shell: the network answers first, the cache when it is slow or offline.
    NetworkFirst,
    /// The immutable runtime: the cache answers first.
    CacheFirst,
}

/// Whether this pathname must pass through untouched (compared in lower case).
pub fn is_never_cached(pathname: &str) -> bool {
    let lower = pathname.to_lowercase();
    NEVER_CACHED
        .iter()
        .any(|p| Regex::new(p).is_ok_and(|r| r.is_match(&lower)))
}

/// Whether this pathname is one of the Leptos `/app` pages or their assets.
pub fn is_app_page(pathname: &str) -> bool {
    Regex::new(&format!("(?i){APP_PAGES}")).is_ok_and(|r| r.is_match(pathname))
}

/// How sw.js answers a request: pass it through, the shell (network-first) or the immutable runtime.
pub fn classify(method: &str, same_origin: bool, pathname: &str) -> Route {
    if method != "GET" || !same_origin {
        return Route::Passthrough;
    }
    if is_never_cached(pathname) {
        return Route::Passthrough;
    }
    if Regex::new(VERSIONED_PKG).is_ok_and(|r| r.is_match(pathname)) {
        return Route::CacheFirst;
    }
    Route::NetworkFirst
}

/// The policy table, in the order the generated JS reads it.
fn policy() -> Value {
    json!({
        "buildIdPattern": BUILD_ID_PATTERN,
        "versionedPkgPattern": VERSIONED_PKG,
        "neverCachedPatterns": NEVER_CACHED,
        "canonicalAppPagePattern": CANONICAL_APP_PAGE,
        "appPagesPattern": APP_PAGES,
        "navigationTimeoutMs": NAVIGATION_TIMEOUT_MS,
        "offlineStatus": OFFLINE_STATUS,
        "startUrlPathname": START_URL_PATHNAME,
        "pageAddressPattern": PAGE_ADDRESS,
        "cacheableStatus": CACHEABLE_STATUS,
        "cacheableTypes": CACHEABLE_TYPES,
        "noStorePattern": NO_STORE,
        "cacheNamePrefix": CACHE_NAME_PREFIX,
        "sameUrlLookup": SAME_URL_LOOKUP,
        "startUrlLookup": START_URL_LOOKUP,
        "anyShellLookup": ANY_SHELL_LOOKUP,
        "canonicalLookup": CANONICAL_LOOKUP
    })
}

const TEMPLATE: &str = r#"// The service worker's routing policy: which requests the worker may touch, and how.
//
// GENERATED from crates/aac-xtask/src/sw_route.rs; do not edit. `cargo run -p aac-xtask -- build ui` writes it
// before it fingerprints the shell, so a rule change always installs a new worker.
//
// Pure: no fetch, cache, DOM or worker API is used here. sw.js loads this file through importScripts (classic
// worker script, no modules); node:test loads it through require. The policy table is the whole contract; the
// functions below only apply it.
(function (root, factory) {
  'use strict';
  var api = factory();
  if (typeof module === 'object' && module !== null && typeof module.exports === 'object') {
    module.exports = api;
  } else {
    root.AacSwRoute = api;
  }
})(typeof self !== 'undefined' ? self : globalThis, function () {
  'use strict';

  /** Written by the build from sw_route.rs's constants. */
  var POLICY = __POLICY__;

  var BUILD_ID_PATTERN = new RegExp(POLICY.buildIdPattern);
  var VERSIONED_PKG = new RegExp(POLICY.versionedPkgPattern);
  var NEVER_CACHED = POLICY.neverCachedPatterns.map(function (p) { return new RegExp(p); });
  var CANONICAL_APP_PAGE = new RegExp(POLICY.canonicalAppPagePattern);
  var APP_PAGES = new RegExp(POLICY.appPagesPattern, 'i');
  var PAGE_ADDRESS = new RegExp(POLICY.pageAddressPattern);
  var NO_STORE = new RegExp(POLICY.noStorePattern, 'i');

  var NAVIGATION_TIMEOUT_MS = POLICY.navigationTimeoutMs;
  var OFFLINE_STATUS = POLICY.offlineStatus;
  var START_URL_PATHNAME = POLICY.startUrlPathname;
  var SAME_URL_IGNORE_SEARCH = POLICY.sameUrlLookup;
  var START_URL = POLICY.startUrlLookup;
  var ANY_NAVIGATION_SHELL = POLICY.anyShellLookup;
  var CANONICAL_LOOKUP = POLICY.canonicalLookup;

  /** The one cache name for a build; every deploy installs a new worker and drops the old caches. */
  function cacheName(buildId) {
    if (!BUILD_ID_PATTERN.test(buildId || '')) throw new Error('Invalid service worker build id.');
    return POLICY.cacheNamePrefix + buildId;
  }

  /** Whether this pathname must pass through untouched (compared in lower case). */
  function isNeverCached(pathname) {
    var lower = String(pathname || '/').toLowerCase();
    return NEVER_CACHED.some(function (pattern) {
      return pattern.test(lower);
    });
  }

  /** Whether this pathname is one of the Leptos /app pages or their assets (never a dashboard shell). */
  function isAppPage(pathname) {
    return APP_PAGES.test(String(pathname || ''));
  }

  /**
   * How sw.js answers a request: 'passthrough' (the worker does not call
   * respondWith), 'network-first' (the shell: the frame page, *.mjs,
   * fonts, icons, page routes) or 'cache-first' (the immutable pkg runtime).
   * `request` is { method, sameOrigin, pathname }; anything cross-origin or not
   * a GET passes through, as do the never-cached paths whatever the method.
   */
  function route(request) {
    if (!request || request.method !== 'GET' || request.sameOrigin !== true) return 'passthrough';
    var pathname = request.pathname || '/';
    if (isNeverCached(pathname)) return 'passthrough';
    if (VERSIONED_PKG.test(pathname)) return 'cache-first';
    return 'network-first';
  }

  /** Navigations race the network against the timeout; subresources wait for their answer. */
  function navigationTimeoutMs(isNavigation) {
    return isNavigation === true ? NAVIGATION_TIMEOUT_MS : 0;
  }

  /**
   * Whether a fetched response may be stored: a plain same-origin 200 the server
   * did not mark `no-store`. Anything else (an opaque cross-origin answer, an
   * error) is served but never written to the cache. Browsers hide Set-Cookie
   * from a worker, so the cookie check only catches synthetic responses; what
   * keeps private data out is route(): /api, /v0 and /ws are never intercepted.
   * `no-cache` (the revalidated shell) is still stored.
   */
  function cacheable(response) {
    if (!response || response.status !== POLICY.cacheableStatus) return false;
    if (POLICY.cacheableTypes.indexOf(response.type) === -1) return false;
    try {
      var headers = response.headers;
      if (headers && typeof headers.has === 'function' && headers.has('set-cookie')) return false;
      var control =
        headers && typeof headers.get === 'function' ? headers.get('cache-control') : null;
      if (typeof control === 'string' && NO_STORE.test(control)) return false;
    } catch {
      return false;
    }
    return true;
  }

  /**
   * Ordered cache lookups for an offline navigation whose own entry missed:
   * the same URL ignoring the query (so /?e2e finds / and /accounts?x=1 finds
   * /accounts), the cached start-URL shell, then any cached navigation shell.
   * Only network-first paths get a shell fallback: /api, /v0, /ws and
   * anything else route() passes through (or serves cache-first) returns no
   * lookups. `request` is { method, sameOrigin, pathname }, as route() takes.
   */
  function navigationFallbackLookups(request) {
    if (route(request) !== 'network-first') return [];
    if (isAppPage(request.pathname)) {
      var alias = CANONICAL_APP_PAGE.test(request.pathname);
      return alias
        ? [
            { lookup: SAME_URL_IGNORE_SEARCH },
            { lookup: CANONICAL_LOOKUP, pathname: request.pathname.slice(0, -1) },
          ]
        : [{ lookup: SAME_URL_IGNORE_SEARCH }];
    }
    return [
      { lookup: SAME_URL_IGNORE_SEARCH },
      { lookup: START_URL, pathname: START_URL_PATHNAME },
      { lookup: ANY_NAVIGATION_SHELL },
    ];
  }

  /**
   * Whether a stored navigation is also stored under the start URL, so the
   * installed app's first offline launch finds a shell. Only HTML page-route
   * navigations qualify: /api, /v0, /ws and anything else route() passes
   * through never mirrors, and neither do subresources (never HTML), the
   * start URL itself or non-navigation requests. `request` is
   * { method, sameOrigin, pathname, isNavigation }; `response` is the fetched
   * response (only its content type is read).
   */
  function shouldMirrorStartUrl(request, response) {
    if (!request || request.isNavigation !== true) return false;
    if (!isHtmlDocument(response)) return false;
    if (route(request) !== 'network-first') return false;
    if (isAppPage(request.pathname)) return false;
    return String(request.pathname || '/') !== START_URL_PATHNAME;
  }

  /**
   * Whether a response is a navigation shell: an HTML document, which is what
   * every page route serves. Subresources (scripts, fonts, icons, the wasm
   * runtime) never qualify, so the any-shell scan cannot answer a document
   * with one of them.
   */
  function isHtmlDocument(response) {
    try {
      var type = response && response.headers ? response.headers.get('content-type') : null;
      return typeof type === 'string' && type.toLowerCase().indexOf('text/html') !== -1;
    } catch {
      return false;
    }
  }

  /**
   * Whether an install-time download may stand in the new copy (sw.js precache): a cacheable 200 that was not
   * redirected, a page address answered with HTML and anything else with something that is not HTML. A missing asset
   * is redirected to the page by the server, so it fails here rather than being stored as the page.
   */
  function precacheable(address, response) {
    if (!cacheable(response) || response.redirected === true) return false;
    var page = PAGE_ADDRESS.test(String(address || '').split('?')[0]);
    return page === isHtmlDocument(response);
  }

  return {
    BUILD_ID_PATTERN: BUILD_ID_PATTERN,
    NAVIGATION_TIMEOUT_MS: NAVIGATION_TIMEOUT_MS,
    OFFLINE_STATUS: OFFLINE_STATUS,
    START_URL_PATHNAME: START_URL_PATHNAME,
    cacheName: cacheName,
    isNeverCached: isNeverCached,
    isAppPage: isAppPage,
    route: route,
    navigationTimeoutMs: navigationTimeoutMs,
    cacheable: cacheable,
    navigationFallbackLookups: navigationFallbackLookups,
    shouldMirrorStartUrl: shouldMirrorStartUrl,
    isHtmlDocument: isHtmlDocument,
    precacheable: precacheable,
  };
});
"#;

/// The generated `sw-route.js` bytes for the current policy.
pub fn render() -> Result<String> {
    let table = serde_json::to_string_pretty(&policy())?;
    // Indent the table two more spaces so it sits inside the module like hand-written JS.
    let table = table.replace('\n', "\n  ");
    Ok(TEMPLATE.replace("__POLICY__", &table))
}

/// Whether a policy table appears in an existing generated file (used to name the drift precisely).
pub fn is_generated(source: &str) -> bool {
    source.contains("GENERATED from crates/aac-xtask/src/sw_route.rs")
        && source.contains("var POLICY = {")
}

/// Write the generated file when it is stale. Idempotent: an in-sync checkout stays clean.
pub fn write(root: &Path) -> Result<()> {
    let path = root.join(PATH);
    let expected = render()?;
    if fs::read_to_string(&path).ok().as_deref() == Some(expected.as_str()) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, &expected)?;
    println!("[i] wrote {PATH} from the Rust routing policy.");
    Ok(())
}

/// Refuse a checkout whose generated worker policy no longer matches this module.
pub fn check(root: &Path) -> Result<()> {
    let path = root.join(PATH);
    let source = fs::read_to_string(&path)
        .map_err(|e| format!("{PATH} is missing ({e}); run cargo run -p aac-xtask -- build ui"))?;
    if !is_generated(&source) {
        return Err(format!(
            "{PATH} is not the generated routing policy; run cargo run -p aac-xtask -- build ui"
        )
        .into());
    }
    if source != render()? {
        return Err(format!(
            "{PATH} is stale against crates/aac-xtask/src/sw_route.rs; run cargo run -p aac-xtask -- build ui"
        )
        .into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(method: &str, same_origin: bool, pathname: &str) -> Route {
        classify(method, same_origin, pathname)
    }

    #[test]
    fn the_shell_routes_network_first_and_the_runtime_cache_first() {
        assert_eq!(rule("GET", true, "/"), Route::NetworkFirst);
        assert_eq!(rule("GET", true, "/index.html"), Route::NetworkFirst);
        assert_eq!(rule("GET", true, "/view-model.mjs"), Route::NetworkFirst);
        assert_eq!(rule("GET", true, "/sw-route.js"), Route::NetworkFirst);
        assert_eq!(rule("GET", true, "/accounts/codex"), Route::NetworkFirst);
        assert_eq!(
            rule("GET", true, "/pkg/0123456789ab/aac_web.js"),
            Route::CacheFirst
        );
        // An unversioned pkg path is never immutable.
        assert_eq!(
            rule("GET", true, "/pkg/latest/aac_web.js"),
            Route::NetworkFirst
        );
    }

    #[test]
    fn apis_sockets_and_foreign_requests_pass_through() {
        for pathname in [
            "/api/auth/check",
            "/api",
            "/api/",
            "/API/accounts/registry",
            "/v0/management/usage",
            "/v0",
            "/V0/MANAGEMENT",
            "/ws",
            "/WS",
        ] {
            assert_eq!(
                rule("GET", true, pathname),
                Route::Passthrough,
                "{pathname}"
            );
        }
        // Lookalikes are shell paths.
        for pathname in ["/apiary", "/v0lt", "/ws-join"] {
            assert_eq!(
                rule("GET", true, pathname),
                Route::NetworkFirst,
                "{pathname}"
            );
        }
        assert_eq!(rule("POST", true, "/api/auth/login"), Route::Passthrough);
        assert_eq!(rule("GET", false, "/api/auth/check"), Route::Passthrough);
        assert_eq!(rule("POST", true, "/"), Route::Passthrough);
        assert_eq!(rule("GET", false, "/"), Route::Passthrough);
    }

    #[test]
    fn app_pages_are_never_the_dashboard_shell() {
        for pathname in [
            "/app/status",
            "/app/scoreboard",
            "/APP/status",
            "/app",
            "/app/pkg/x.wasm",
        ] {
            assert!(is_app_page(pathname), "{pathname}");
            assert_eq!(
                rule("GET", true, pathname),
                Route::NetworkFirst,
                "{pathname}"
            );
        }
        for pathname in [
            "/",
            "/status",
            "/scoreboard",
            "/apps",
            "/application",
            "/accounts/app",
        ] {
            assert!(!is_app_page(pathname), "{pathname}");
        }
    }

    #[test]
    fn the_policy_table_and_the_reader_agree() {
        let source = render().expect("render");
        assert!(is_generated(&source));
        // The table is printed from the same constants classify() uses.
        for needle in [
            BUILD_ID_PATTERN,
            VERSIONED_PKG,
            CANONICAL_APP_PAGE,
            APP_PAGES,
            PAGE_ADDRESS,
            CACHE_NAME_PREFIX,
            SAME_URL_LOOKUP,
            START_URL_LOOKUP,
            ANY_SHELL_LOOKUP,
            CANONICAL_LOOKUP,
        ] {
            assert!(source.contains(needle), "generated file lacks {needle}");
        }
        // JSON escapes the backslashes of a regular expression; the generated source must carry the escaped form.
        assert!(source.contains(&json!(NO_STORE).to_string()));
        assert!(source.contains(&format!("\"navigationTimeoutMs\": {NAVIGATION_TIMEOUT_MS}")));
        assert!(source.contains(&format!("\"offlineStatus\": {OFFLINE_STATUS}")));
    }

    #[test]
    fn the_generated_reader_answers_exactly_like_the_rust_table() {
        let Ok(node) = std::process::Command::new("node").arg("--version").output() else {
            eprintln!("skipped: no node on this host");
            return;
        };
        assert!(node.status.success(), "node --version failed");
        let dir =
            std::env::temp_dir().join(format!("aac-sw-route-{}-{}", std::process::id(), "test"));
        fs::create_dir_all(&dir).expect("temp");
        let file = dir.join("sw-route.js");
        fs::write(&file, render().expect("render")).expect("write");
        let script = format!(
            "const m=require({file:?});const in_=JSON.parse(process.argv[1]);const out=`${{m.NAVIGATION_TIMEOUT_MS}} ${{m.OFFLINE_STATUS}} ${{m.START_URL_PATHNAME}}`;\
             const rows=in_.map(r=>m.route({{method:r[0],sameOrigin:r[1],pathname:r[2]}}));\
             console.log(JSON.stringify([out,rows]));",
            file = file.to_string_lossy()
        );
        let cases: Vec<(&str, bool, &str)> = vec![
            ("GET", true, "/"),
            ("GET", true, "/api"),
            ("GET", true, "/API/x"),
            ("GET", true, "/pkg/0123456789ab/aac_web.js"),
            ("GET", true, "/pkg/not-hex/a"),
            ("POST", true, "/"),
            ("GET", false, "/"),
            ("GET", true, "/app/status"),
        ];
        let json_cases = serde_json::to_string(&cases).expect("cases");
        let out = std::process::Command::new("node")
            .args(["-e", &script, &json_cases])
            .output()
            .expect("node");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let value: Value = serde_json::from_slice(&out.stdout).expect("json");
        assert_eq!(
            value[0].as_str().expect("constants"),
            format!("{NAVIGATION_TIMEOUT_MS} {OFFLINE_STATUS} {START_URL_PATHNAME}")
        );
        for (case, got) in cases.iter().zip(value[1].as_array().expect("rows")) {
            let expected = match classify(case.0, case.1, case.2) {
                Route::Passthrough => "passthrough",
                Route::NetworkFirst => "network-first",
                Route::CacheFirst => "cache-first",
            };
            assert_eq!(got.as_str(), Some(expected), "{}", case.2);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_committed_policy_is_generated() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        check(&root).expect("run cargo run -p aac-xtask -- build sw-route");
    }

    #[test]
    fn check_refuses_a_missing_or_edited_file() {
        let dir = std::env::temp_dir().join(format!("aac-sw-check-{}-test", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp");
        let path = dir.join(PATH);
        assert!(check(&dir).is_err(), "missing file must fail");
        fs::create_dir_all(path.parent().expect("parent")).expect("parent");
        fs::write(&path, render().expect("render")).expect("write");
        assert!(check(&dir).is_ok());
        fs::write(&path, "// edited").expect("write");
        assert!(check(&dir).is_err(), "edited file must fail");
        let _ = fs::remove_dir_all(&dir);
    }
}
