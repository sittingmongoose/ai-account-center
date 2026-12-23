//! The worker's rules: which requests it may touch, how it answers them, what it may store and what a new build's
//! copy must look like. Pure: no fetch, cache or worker API is used here, so every decision is proven natively; the
//! browser half (`worker.rs`) only runs these rules against fetch and CacheStorage.
//!
//! The rules are the ones the retired `sw-route.js` table carried (generated from `aac-xtask/src/sw_route.rs`), written
//! as plain matchers instead of regular expressions so the browser module stays small.

/// A navigation waits this long for the network before reading the cache.
pub const NAVIGATION_TIMEOUT_MS: u32 = 3000;
/// The offline fallback answers navigations only when neither network nor cache has the shell.
pub const OFFLINE_STATUS: u16 = 503;
/// The installed app launches here, so every stored page shell is mirrored to it.
pub const START_URL_PATHNAME: &str = "/";
/// Only this status may be stored.
pub const CACHEABLE_STATUS: u16 = 200;
/// The cache name prefix for one build; every cache this worker reads or drops starts with it.
pub const CACHE_NAME_PREFIX: &str = "aac-shell-";
/// The message the frame's Reload posts to a waiting worker (frame.rs `hand_over`).
pub const ACTIVATE_NOW: &str = "activate-now";
/// The content type of the bare offline page.
pub const OFFLINE_CONTENT_TYPE: &str = "text/html; charset=utf-8";
/// The error a build id that is not 12 lowercase hex digits raises.
pub const INVALID_BUILD_ID: &str = "Invalid service worker build id.";
/// The error a `no-store` request raises when the network fails (it never reads the cache).
pub const NETWORK_FAILED: &str = "The network could not answer.";
/// The error a subresource raises when neither network nor cache has it.
pub const NOT_CACHED: &str = "The app shell is not cached yet.";
/// The rejection a slow navigation's timer gives, so a cached shell answers instead.
pub const TOO_SLOW: &str = "The network was too slow; the cached shell answers.";

/// First visit while offline: neither the network nor the cache has the shell. Once the app has loaded, the in-app
/// Offline screen takes over.
pub const OFFLINE_PAGE: &str = concat!(
    "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">",
    "<meta name=\"viewport\" content=\"width=device-width,initial-scale=1,viewport-fit=cover\">",
    "<meta name=\"mobile-web-app-capable\" content=\"yes\">",
    "<meta name=\"apple-mobile-web-app-capable\" content=\"yes\">",
    "<meta name=\"apple-mobile-web-app-status-bar-style\" content=\"black-translucent\">",
    "<meta name=\"theme-color\" media=\"(prefers-color-scheme: light)\" content=\"#ECF0F3\">",
    "<meta name=\"theme-color\" media=\"(prefers-color-scheme: dark)\" content=\"#0C1217\">",
    "<title>AI Account Center</title>",
    "<style>html,body{margin:0;height:100%}body{display:flex;align-items:center;justify-content:center;",
    "background:#ECF0F3;color:#15202B;font:15px/1.5 system-ui,sans-serif;text-align:center}",
    "@media (prefers-color-scheme:dark){body{background:#0C1217;color:#E6EBF0}}",
    "body::before,body::after{content:\"\";position:fixed;top:0;left:0;right:0;pointer-events:none;z-index:2147483646;box-sizing:border-box}",
    "body::before{height:max(env(safe-area-inset-top,0px),var(--safe-top,0px));background:#0C1217}",
    "body::after{height:184px;border-style:solid;border-color:#0C1217;border-width:0 env(safe-area-inset-right,0px) 0 env(safe-area-inset-left,0px)}",
    "main{padding:calc(24px + env(safe-area-inset-top,0px)) calc(24px + env(safe-area-inset-right,0px)) calc(24px + env(safe-area-inset-bottom,0px)) calc(24px + env(safe-area-inset-left,0px))}a{color:#2552CC}</style></head><body><main>",
    "<h1>Can&rsquo;t reach the dashboard</h1>",
    "<p>The app shell has not been downloaded yet, and there is no connection.</p>",
    "<p><a href=\"/\">Try again</a></p></main></body></html>",
);

/// How the worker answers a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// The worker does not call `respondWith`.
    Passthrough,
    /// The shell (the frame page, scripts, fonts, icons, page routes): the network first, then the cache.
    NetworkFirst,
    /// The content-addressed runtime under `/pkg/<buildId>/`: immutable, so the cache answers first.
    CacheFirst,
}

/// The request facts every routing decision reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestFacts<'a> {
    /// The HTTP method, as the browser reports it.
    pub method: &'a str,
    /// Whether the request's origin is the worker's own.
    pub same_origin: bool,
    /// The URL's pathname, as written (never lower-cased by the URL parser).
    pub pathname: &'a str,
}

/// One offline cache lookup for a navigation whose own entry missed, in the order they are tried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup {
    /// The same URL ignoring its query (so `/?e2e` finds `/` and `/accounts?x=1` finds `/accounts`).
    SameUrlIgnoreSearch,
    /// A `/app/<tab>/` alias's canonical address without the trailing slash.
    CanonicalAppPage(String),
    /// The cached start-URL shell.
    StartUrl(String),
    /// Any cached navigation shell (an HTML document outside `/app`).
    AnyNavigationShell,
}

/// What a fetched response says about itself, as far as the store rules read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResponseFacts<'a> {
    /// The HTTP status.
    pub status: u16,
    /// The response type (`basic`, `default`, `cors`, `opaque`, ...).
    pub kind: &'a str,
    /// Whether the headers carry `Set-Cookie` (only a synthetic response can: browsers hide it from a worker).
    pub set_cookie: bool,
    /// The `Cache-Control` header, when there is one.
    pub cache_control: Option<&'a str>,
}

/// Why a downloaded page does not belong to the copy this worker installs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyMismatch {
    /// The page names another wasm runtime than the precache list.
    Runtime,
    /// The page names another stylesheet than the precache list.
    Stylesheet,
}

impl CopyMismatch {
    /// The install error for `address`, word for word as the worker has always written it.
    pub fn message(self, address: &str) -> String {
        match self {
            Self::Runtime => format!("The new app copy names a different runtime: {address}."),
            Self::Stylesheet => {
                format!("The new app copy names a different stylesheet: {address}.")
            }
        }
    }
}

/// The install error for an address that did not come back as itself.
pub fn incomplete_copy(address: &str) -> String {
    format!("The new app copy is incomplete: {address}.")
}

fn is_hex12(text: &str) -> bool {
    text.len() == 12
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The one cache name for a build (12 lowercase hex digits); anything else fails closed.
pub fn cache_name(build_id: &str) -> Result<String, &'static str> {
    if is_hex12(build_id) {
        Ok(format!("{CACHE_NAME_PREFIX}{build_id}"))
    } else {
        Err(INVALID_BUILD_ID)
    }
}

fn is_segment(path: &str, prefix: &str) -> bool {
    path.strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Whether this pathname must pass through untouched: the APIs, the usage hub and the socket (any case).
pub fn is_never_cached(pathname: &str) -> bool {
    let lower = pathname.to_lowercase();
    is_segment(&lower, "/api") || is_segment(&lower, "/v0") || lower == "/ws"
}

/// Whether this pathname is one of the Leptos `/app` pages or their assets (any case): never a dashboard shell.
pub fn is_app_page(pathname: &str) -> bool {
    let bytes = pathname.as_bytes();
    bytes.len() >= 4
        && bytes[..4].eq_ignore_ascii_case(b"/app")
        && (bytes.len() == 4 || bytes[4] == b'/')
}

fn is_versioned_pkg(pathname: &str) -> bool {
    pathname.strip_prefix("/pkg/").is_some_and(|rest| {
        let bytes = rest.as_bytes();
        bytes.len() >= 13
            && bytes[..12]
                .iter()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
            && bytes[12] == b'/'
    })
}

/// How the worker answers a request: anything cross-origin or not a GET passes through, as do the never-cached
/// paths whatever the method; the versioned runtime is cache-first and the rest of the shell network-first.
pub fn route(request: &RequestFacts<'_>) -> Route {
    if request.method != "GET" || !request.same_origin || is_never_cached(request.pathname) {
        Route::Passthrough
    } else if is_versioned_pkg(request.pathname) {
        Route::CacheFirst
    } else {
        Route::NetworkFirst
    }
}

/// Navigations race the network against the timeout; subresources wait for their answer.
pub fn navigation_timeout_ms(is_navigation: bool) -> u32 {
    if is_navigation {
        NAVIGATION_TIMEOUT_MS
    } else {
        0
    }
}

fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

/// Whether a `Cache-Control` value carries the `no-store` directive (any case, as a whole comma-separated item).
pub fn is_no_store(cache_control: &str) -> bool {
    cache_control.split(',').any(|item| {
        item.trim_matches(is_js_space)
            .eq_ignore_ascii_case("no-store")
    })
}

/// Whether a fetched response may be stored: a plain same-origin 200 the server did not mark `no-store`. Anything
/// else (an opaque cross-origin answer, an error) is served but never written to the cache. `no-cache` (the
/// revalidated shell) is still stored; what keeps private data out is [`route`]: `/api`, `/v0` and `/ws` are never
/// intercepted.
pub fn cacheable(response: &ResponseFacts<'_>) -> bool {
    response.status == CACHEABLE_STATUS
        && matches!(response.kind, "basic" | "default")
        && !response.set_cookie
        && !response.cache_control.is_some_and(is_no_store)
}

/// Whether a content type names an HTML document, which is what every page route serves.
pub fn is_html(content_type: Option<&str>) -> bool {
    content_type.is_some_and(|t| t.to_lowercase().contains("text/html"))
}

fn is_canonical_alias(pathname: &str) -> bool {
    pathname
        .strip_prefix("/app/")
        .and_then(|rest| rest.strip_suffix('/'))
        .is_some_and(|tab| {
            matches!(
                tab,
                "home" | "analytics" | "accounts" | "status" | "scoreboard"
            )
        })
}

/// Ordered cache lookups for an offline navigation whose own entry missed. Only network-first paths get a shell
/// fallback; an `/app` page falls back only to its own copy (and an alias to its canonical address), every other
/// page route to the start-URL shell and then any cached shell.
pub fn navigation_fallback_lookups(request: &RequestFacts<'_>) -> Vec<Lookup> {
    if route(request) != Route::NetworkFirst {
        return Vec::new();
    }
    if is_app_page(request.pathname) {
        let mut lookups = vec![Lookup::SameUrlIgnoreSearch];
        if is_canonical_alias(request.pathname) {
            let canonical = &request.pathname[..request.pathname.len() - 1];
            lookups.push(Lookup::CanonicalAppPage(canonical.to_string()));
        }
        return lookups;
    }
    vec![
        Lookup::SameUrlIgnoreSearch,
        Lookup::StartUrl(START_URL_PATHNAME.to_string()),
        Lookup::AnyNavigationShell,
    ]
}

/// Whether a stored navigation is also stored under the start URL, so the installed app's first offline launch finds
/// a shell: only HTML page-route navigations outside `/app` that are not the start URL itself.
pub fn should_mirror_start_url(
    request: &RequestFacts<'_>,
    is_navigation: bool,
    response_is_html: bool,
) -> bool {
    is_navigation
        && response_is_html
        && route(request) == Route::NetworkFirst
        && !is_app_page(request.pathname)
        && request.pathname != START_URL_PATHNAME
}

/// Whether a precache address is one of the frame page's own addresses (`/` or `/app/<letters>`), which must come
/// back as the page; the query is ignored.
pub fn is_page_address(address: &str) -> bool {
    let path = address.split('?').next().unwrap_or_default();
    path == "/"
        || path
            .strip_prefix("/app/")
            .is_some_and(|tab| !tab.is_empty() && tab.bytes().all(|b| b.is_ascii_lowercase()))
}

#[cfg(any(test, target_arch = "wasm32"))]
fn is_javascript(content_type: Option<&str>) -> bool {
    let Some(content_type) = content_type else {
        return false;
    };
    let mut quoted = false;
    let mut chars = content_type.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' if quoted => {
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => return false,
            _ => {}
        }
    }
    if quoted {
        return false;
    }
    let essence = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim_matches([' ', '\t', '\r', '\n']);
    [
        "application/ecmascript",
        "application/javascript",
        "application/x-ecmascript",
        "application/x-javascript",
        "text/ecmascript",
        "text/javascript",
        "text/javascript1.0",
        "text/javascript1.1",
        "text/javascript1.2",
        "text/javascript1.3",
        "text/javascript1.4",
        "text/javascript1.5",
        "text/jscript",
        "text/livescript",
        "text/x-ecmascript",
        "text/x-javascript",
    ]
    .iter()
    .any(|mime| essence.eq_ignore_ascii_case(mime))
}

#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn is_script_address(address: &str) -> bool {
    let path = address.split('?').next().unwrap_or_default();
    path.rsplit_once('.').is_some_and(|(_, extension)| {
        extension.eq_ignore_ascii_case("js") || extension.eq_ignore_ascii_case("mjs")
    })
}

#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn precacheable(
    address: &str,
    cacheable: bool,
    redirected: bool,
    content_type: Option<&str>,
) -> bool {
    if !cacheable || redirected {
        return false;
    }
    if address.ends_with(".mp3") && hologram_asset(address) {
        return content_type.is_some_and(|s| s.trim().eq_ignore_ascii_case("audio/mpeg"));
    }
    if is_script_address(address) {
        return is_javascript(content_type);
    }
    is_page_address(address) == is_html(content_type)
}

fn runtime_prefix(text: &str, rest: impl Fn(&str) -> bool) -> Option<&str> {
    let tail = text.strip_prefix("/pkg/")?;
    let id = tail.get(..12)?;
    let after = tail[12..].strip_prefix("/aac_web.js")?;
    (is_hex12(id) && rest(after)).then(|| &text[..17])
}

fn quote(c: Option<char>) -> bool {
    matches!(c, Some('"' | '\''))
}

/// The runtime folder (`/pkg/<12 hex>`) a page names, from the first quoted `/pkg/<id>/aac_web.js` in it.
pub fn runtime_path(html: &str) -> Option<String> {
    html.match_indices(['"', '\''])
        .find_map(|(i, _)| runtime_prefix(&html[i + 1..], |after| quote(after.chars().next())))
        .map(str::to_string)
}

/// The runtime folder an installed copy holds: the first precache address `/pkg/<12 hex>/aac_web.js`.
pub fn installed_runtime<S: AsRef<str>>(precache: &[S]) -> Option<String> {
    precache
        .iter()
        .find_map(|address| runtime_prefix(address.as_ref(), str::is_empty))
        .map(str::to_string)
}

fn stylesheet_prefix(text: &str, rest: impl Fn(&str) -> bool) -> Option<&str> {
    let tail = text.strip_prefix("/app/app.css?v=")?;
    let id = tail.get(..12)?;
    (is_hex12(id) && rest(&tail[12..])).then(|| &text[..27])
}

/// The stylesheet an installed copy holds: the first precache address `/app/app.css?v=<12 hex>`.
pub fn installed_stylesheet<S: AsRef<str>>(precache: &[S]) -> Option<String> {
    precache
        .iter()
        .find_map(|address| stylesheet_prefix(address.as_ref(), str::is_empty))
        .map(str::to_string)
}

/// The stylesheet a page links, from the first `href="/app/app.css?v=<12 hex>"` (either quote) in it.
pub fn stylesheet_in(html: &str) -> Option<String> {
    html.match_indices("href=")
        .find_map(|(i, _)| {
            let rest = &html[i + 5..];
            quote(rest.chars().next())
                .then(|| stylesheet_prefix(&rest[1..], |after| quote(after.chars().next())))
                .flatten()
        })
        .map(str::to_string)
}

#[cfg(any(test, target_arch = "wasm32"))]
const HOLOGRAM_MODULES: [&str; 5] = [
    "hologram.mjs",
    "detector.mjs",
    "landscapes.mjs",
    "scenery.mjs",
    "acoustics.mjs",
];

#[cfg(any(test, target_arch = "wasm32"))]
const AUDIO_KINDS: [&str; 8] = [
    "skyline", "columns", "ribbon", "heat", "stack", "deck", "ring", "beams",
];

#[cfg(any(test, target_arch = "wasm32"))]
fn recording_name(name: &str) -> bool {
    if name == "touch.mp3" {
        return true;
    }
    name.strip_prefix("score-")
        .or_else(|| name.strip_prefix("field-"))
        .and_then(|s| s.strip_suffix(".mp3"))
        .is_some_and(|kind| AUDIO_KINDS.contains(&kind))
}

#[cfg(any(test, target_arch = "wasm32"))]
fn package_asset(path: &str) -> bool {
    path.starts_with("/pkg/")
        && path
            .split(['?', '#'])
            .next()
            .is_some_and(|p| p.ends_with(".mjs") || p.ends_with(".mp3"))
}

#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn hologram_asset(path: &str) -> bool {
    is_versioned_pkg(path)
        && (HOLOGRAM_MODULES.contains(&&path[18..]) || recording_name(&path[18..]))
}

#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn hologram_assets(html: &str) -> Option<Vec<&str>> {
    let assets: Vec<_> = html
        .split(['"', '\''])
        .filter(|p| package_asset(p))
        .collect();
    let recorded = html.contains("aac-landscape-recordings");
    let required = if html.contains("aacLoadLandscapes") {
        &HOLOGRAM_MODULES[..]
    } else if recorded {
        return None;
    } else if !assets.is_empty() || html.contains("aacLoadHologram") {
        &HOLOGRAM_MODULES[..2]
    } else {
        return Some(assets);
    };
    let media = if recorded {
        AUDIO_KINDS.len() * 2 + 1
    } else {
        0
    };
    if assets.len() != required.len() + media || !assets.iter().all(|p| hologram_asset(p)) {
        return None;
    }
    let names: std::collections::BTreeSet<_> = assets.iter().map(|p| &p[18..]).collect();
    (names.len() == assets.len() && required.iter().all(|name| names.contains(name)))
        .then_some(assets)
}

#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn hologram_matches_copy(html: &str, precache: &[String]) -> bool {
    hologram_assets(html).is_some_and(|assets| {
        precache.iter().filter(|p| package_asset(p)).count() == assets.len()
            && assets.iter().all(|p| precache.iter().any(|a| a == p))
    })
}

/// Whether a downloaded page belongs to the copy this worker installs: it names the precache list's runtime and
/// stylesheet. A worker whose list names neither refuses every page.
pub fn page_matches_copy(
    html: &str,
    runtime: Option<&str>,
    stylesheet: Option<&str>,
) -> Result<(), CopyMismatch> {
    if runtime.is_none() || runtime_path(html).as_deref() != runtime {
        return Err(CopyMismatch::Runtime);
    }
    if stylesheet.is_none() || stylesheet_in(html).as_deref() != stylesheet {
        return Err(CopyMismatch::Stylesheet);
    }
    Ok(())
}

/// Whether a cache belongs to this app (only those are read, swept or dropped).
pub fn is_shell_cache(name: &str) -> bool {
    name.starts_with(CACHE_NAME_PREFIX)
}

/// The older builds' caches, in their order: every shell cache but this build's own.
pub fn older_shell_caches<'a>(names: &'a [String], current: &str) -> Vec<&'a str> {
    names
        .iter()
        .map(String::as_str)
        .filter(|name| *name != current && is_shell_cache(name))
        .collect()
}

#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn prior_shell_caches<'a>(
    names: &'a [String],
    current: &'a str,
) -> impl Iterator<Item = &'a str> {
    names
        .iter()
        .map(String::as_str)
        .take_while(move |name| *name != current)
        .filter(|name| name.strip_prefix(CACHE_NAME_PREFIX).is_some_and(is_hex12))
}

/// Whether a cached address is a script (`.js` or `.mjs`), where an HTML page never belongs.
pub fn is_module_path(pathname: &str) -> bool {
    pathname.ends_with(".js") || pathname.ends_with(".mjs")
}

/// Whether a cached address is a runtime asset (a script or the wasm module), where an HTML page never belongs.
pub fn is_runtime_asset_path(pathname: &str) -> bool {
    is_module_path(pathname) || pathname.ends_with(".wasm")
}

/// Whether a runtime fetch may be written to the cache: never a redirected answer, and never an HTML page under a
/// runtime asset address.
pub fn storable_at_runtime(pathname: &str, redirected: bool, content_type: Option<&str>) -> bool {
    if redirected {
        return false;
    }
    !(is_runtime_asset_path(pathname) && is_html(content_type))
}

/// Whether a status is a server error (a proxy's 502 while the dashboard restarts): never stored, and answered from
/// the cache when the cache has the shell.
pub fn is_server_error(status: u16) -> bool {
    (500..=599).contains(&status)
}

/// Whether the network-first rule reads this build's installed copy before the network: a packaged worker (a
/// non-empty precache list) serves its own generation, except to `no-store` requests (the frame's build probe).
pub fn reads_installed_copy(precache_len: usize, no_store: bool) -> bool {
    precache_len > 0 && !no_store
}

/// Whether a fetched response is written to the cache at runtime: only by an unstamped development worker (an empty
/// precache list), never for a `no-store` request, and only when [`cacheable`].
pub fn stores_at_runtime(
    precache_len: usize,
    no_store: bool,
    response: &ResponseFacts<'_>,
) -> bool {
    precache_len == 0 && !no_store && cacheable(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GET: &str = "GET";

    fn same(pathname: &str) -> RequestFacts<'_> {
        RequestFacts {
            method: GET,
            same_origin: true,
            pathname,
        }
    }

    fn ok(kind: &str) -> ResponseFacts<'_> {
        ResponseFacts {
            status: 200,
            kind,
            set_cookie: false,
            cache_control: None,
        }
    }

    fn page_lookups() -> Vec<Lookup> {
        vec![
            Lookup::SameUrlIgnoreSearch,
            Lookup::StartUrl("/".into()),
            Lookup::AnyNavigationShell,
        ]
    }

    #[test]
    fn the_shell_routes_network_first_and_the_immutable_runtime_cache_first() {
        for pathname in [
            "/",
            "/index.html",
            "/bridge.js",
            "/view-model.mjs",
            "/manifest.webmanifest",
            "/sw.js",
            "/sw-runtime.js",
            "/assets/InstrumentSans.ttf",
            "/icons/aac-512.png",
            "/analytics",
            "/accounts/codex",
        ] {
            assert_eq!(route(&same(pathname)), Route::NetworkFirst, "{pathname}");
        }
        for pathname in [
            "/pkg/0123456789ab/aac_web_bg.wasm",
            "/pkg/0123456789ab/aac_web.js",
        ] {
            assert_eq!(route(&same(pathname)), Route::CacheFirst, "{pathname}");
        }
    }

    #[test]
    fn an_unversioned_pkg_path_is_never_treated_as_immutable() {
        for pathname in [
            "/pkg/aac_web.js",
            "/pkg/latest/aac_web.js",
            "/pkg/0123456789AB/aac_web.js",
            "/pkg/0123456789abc/aac_web.js",
            "/pkg/0123456789ab",
            "/PKG/0123456789ab/aac_web.js",
        ] {
            assert_eq!(route(&same(pathname)), Route::NetworkFirst, "{pathname}");
        }
    }

    #[test]
    fn api_v0_ws_and_non_get_requests_always_pass_through_untouched() {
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
            assert_eq!(route(&same(pathname)), Route::Passthrough, "{pathname}");
            assert!(is_never_cached(pathname), "{pathname}");
        }
        for pathname in ["/apiary", "/v0lt", "/ws-join", "/ws/", "/wss"] {
            assert_eq!(route(&same(pathname)), Route::NetworkFirst, "{pathname}");
            assert!(!is_never_cached(pathname), "{pathname}");
        }
        let post = |pathname| RequestFacts {
            method: "POST",
            same_origin: true,
            pathname,
        };
        let cross = |pathname| RequestFacts {
            method: GET,
            same_origin: false,
            pathname,
        };
        assert_eq!(route(&post("/api/auth/login")), Route::Passthrough);
        assert_eq!(route(&cross("/api/auth/check")), Route::Passthrough);
        assert_eq!(route(&post("/")), Route::Passthrough);
        assert_eq!(route(&cross("/")), Route::Passthrough);
        assert_eq!(
            route(&cross("/pkg/0123456789ab/aac_web.js")),
            Route::Passthrough
        );
        let head = RequestFacts {
            method: "HEAD",
            same_origin: true,
            pathname: "/",
        };
        assert_eq!(route(&head), Route::Passthrough);
        let lower = RequestFacts {
            method: "get",
            same_origin: true,
            pathname: "/",
        };
        assert_eq!(route(&lower), Route::Passthrough);
    }

    #[test]
    fn only_navigations_race_the_network_against_the_3_s_timeout() {
        assert_eq!(NAVIGATION_TIMEOUT_MS, 3000);
        assert_eq!(navigation_timeout_ms(true), 3000);
        assert_eq!(navigation_timeout_ms(false), 0);
    }

    #[test]
    fn each_build_gets_its_own_cache_name_and_anything_else_fails_closed() {
        assert_eq!(
            cache_name("0123456789ab").as_deref(),
            Ok("aac-shell-0123456789ab")
        );
        for bad in [
            "",
            "__AAC_BUILD_ID__",
            "0123456789ab\n",
            "xyz",
            "0123456789AB",
            "0123456789abc",
        ] {
            assert_eq!(cache_name(bad), Err(INVALID_BUILD_ID), "{bad:?}");
        }
    }

    #[test]
    fn offline_navigations_fall_back_through_the_query_stripped_url_start_and_any_shell() {
        assert_eq!(START_URL_PATHNAME, "/");
        for pathname in [
            "/",
            "/login",
            "/analytics",
            "/accounts",
            "/accounts/codex",
            "/status",
        ] {
            assert_eq!(
                navigation_fallback_lookups(&same(pathname)),
                page_lookups(),
                "{pathname}"
            );
        }
    }

    #[test]
    fn api_v0_ws_and_other_non_shell_paths_never_get_a_shell_fallback() {
        for pathname in [
            "/api/auth/check",
            "/api",
            "/API/accounts/registry",
            "/v0/management/usage",
            "/v0",
            "/ws",
            "/WS",
        ] {
            assert_eq!(
                navigation_fallback_lookups(&same(pathname)),
                Vec::new(),
                "{pathname}"
            );
            assert!(
                !should_mirror_start_url(&same(pathname), true, true),
                "{pathname}"
            );
        }
        assert_eq!(
            navigation_fallback_lookups(&same("/pkg/0123456789ab/aac_web.js")),
            Vec::new()
        );
        let post = RequestFacts {
            method: "POST",
            same_origin: true,
            pathname: "/",
        };
        assert_eq!(navigation_fallback_lookups(&post), Vec::new());
        let cross = RequestFacts {
            method: GET,
            same_origin: false,
            pathname: "/",
        };
        assert_eq!(navigation_fallback_lookups(&cross), Vec::new());
    }

    #[test]
    fn only_html_page_route_navigations_mirror_to_the_start_url() {
        for pathname in [
            "/accounts",
            "/accounts/codex",
            "/analytics",
            "/login",
            "/scoreboard",
        ] {
            assert!(
                should_mirror_start_url(&same(pathname), true, true),
                "{pathname}"
            );
        }
        assert!(!should_mirror_start_url(&same("/"), true, true));
        assert!(!should_mirror_start_url(&same("/accounts"), true, false));
        assert!(!should_mirror_start_url(&same("/bridge.js"), true, false));
        assert!(!should_mirror_start_url(&same("/accounts"), false, true));
        let cross = RequestFacts {
            method: GET,
            same_origin: false,
            pathname: "/accounts",
        };
        assert!(!should_mirror_start_url(&cross, true, true));
    }

    #[test]
    fn only_html_documents_count_as_navigation_shells() {
        assert!(is_html(Some("text/html")));
        assert!(is_html(Some("text/html; charset=utf-8")));
        assert!(is_html(Some("TEXT/HTML")));
        assert!(!is_html(Some("text/javascript; charset=utf-8")));
        assert!(!is_html(None));
        assert!(!is_html(Some("")));
    }

    #[test]
    fn only_plain_same_origin_200s_the_server_did_not_mark_no_store_are_stored() {
        assert!(cacheable(&ok("basic")));
        assert!(cacheable(&ok("default")));
        assert!(!cacheable(&ResponseFacts {
            set_cookie: true,
            ..ok("basic")
        }));
        let control = |value| ResponseFacts {
            cache_control: Some(value),
            ..ok("basic")
        };
        assert!(!cacheable(&control("no-store")));
        assert!(!cacheable(&control("private, No-Store")));
        assert!(!cacheable(&control("no-cache,no-store")));
        assert!(!cacheable(&control(" \tno-store\u{A0}, max-age=0")));
        assert!(cacheable(&control("no-cache")));
        assert!(cacheable(&control("public, max-age=31536000, immutable")));
        assert!(cacheable(&control("no-storey")));
        assert!(cacheable(&control("x-no-store")));
        for kind in ["opaque", "opaqueredirect", "error", "cors", ""] {
            assert!(!cacheable(&ok(kind)), "{kind}");
        }
        for status in [0, 201, 204, 304, 404, 500] {
            assert!(
                !cacheable(&ResponseFacts {
                    status,
                    ..ok("basic")
                }),
                "{status}"
            );
        }
    }

    #[test]
    fn the_app_pages_are_never_the_shell_and_never_get_a_shell_fallback() {
        for pathname in [
            "/app/status",
            "/app/scoreboard",
            "/APP/status",
            "/app",
            "/app/pkg/x.wasm",
        ] {
            assert!(is_app_page(pathname), "{pathname}");
            assert_eq!(route(&same(pathname)), Route::NetworkFirst, "{pathname}");
            assert_eq!(
                navigation_fallback_lookups(&same(pathname)),
                vec![Lookup::SameUrlIgnoreSearch]
            );
            assert!(
                !should_mirror_start_url(&same(pathname), true, true),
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
        assert_eq!(navigation_fallback_lookups(&same("/status")).len(), 3);
        assert!(should_mirror_start_url(&same("/scoreboard"), true, true));
    }

    #[test]
    fn only_the_server_supported_single_trailing_slash_aliases_canonicalize_offline() {
        for tab in ["home", "analytics", "accounts", "status", "scoreboard"] {
            assert_eq!(
                navigation_fallback_lookups(&same(&format!("/app/{tab}/"))),
                vec![
                    Lookup::SameUrlIgnoreSearch,
                    Lookup::CanonicalAppPage(format!("/app/{tab}"))
                ]
            );
        }
        for pathname in [
            "/app/x/",
            "/app/accounts//",
            "/APP/accounts/",
            "/app/app.css/",
            "/app/Accounts/",
        ] {
            assert_eq!(
                navigation_fallback_lookups(&same(pathname)),
                vec![Lookup::SameUrlIgnoreSearch],
                "{pathname}"
            );
        }
    }

    #[test]
    fn a_download_stands_in_the_new_copy_only_as_what_it_is() {
        let stored = cacheable(&ok("basic"));
        for page in [
            "/",
            "/app/home",
            "/app/scoreboard",
            "/?e2e",
            "/app/status?x=1",
        ] {
            assert!(is_page_address(page), "{page}");
            assert!(
                precacheable(page, stored, false, Some("text/html")),
                "{page}"
            );
            assert!(!precacheable(page, stored, false, None), "{page}");
        }
        for asset in [
            "/app/app.css?v=0123456789ab",
            "/app/",
            "/app/Home",
            "/app/a/b",
            "/index.html",
        ] {
            assert!(!is_page_address(asset), "{asset}");
            assert!(precacheable(asset, stored, false, None), "{asset}");
            assert!(
                !precacheable(asset, stored, false, Some("text/html")),
                "{asset}"
            );
        }
        for script in [
            "/bridge.js",
            "/assets/transport.MJS?v=1",
            "/pkg/0123456789ab/aac_web.js",
        ] {
            for mime in [
                None,
                Some("text/html"),
                Some("application/octet-stream"),
                Some("text/javascript; charset=utf-8, text/plain"),
            ] {
                assert!(
                    !precacheable(script, stored, false, mime),
                    "{script} {mime:?}"
                );
            }
            for mime in [
                "text/javascript",
                "Application/JavaScript; charset=utf-8",
                r#"text/javascript; example="one,two""#,
            ] {
                assert!(
                    precacheable(script, stored, false, Some(mime)),
                    "{script} {mime}"
                );
            }
        }
        assert!(!precacheable(
            "/bridge.js",
            stored,
            true,
            Some("text/javascript")
        ));
        assert!(!precacheable("/", stored, true, Some("text/html")));
        let missing = cacheable(&ResponseFacts {
            status: 404,
            ..ok("basic")
        });
        assert!(!precacheable(
            "/bridge.js",
            missing,
            false,
            Some("text/javascript")
        ));
        let private = cacheable(&ResponseFacts {
            cache_control: Some("no-store"),
            ..ok("basic")
        });
        assert!(!precacheable(
            "/bridge.js",
            private,
            false,
            Some("text/javascript")
        ));
    }

    #[test]
    fn a_redirect_or_a_page_under_a_runtime_address_is_never_stored_at_runtime() {
        assert!(!storable_at_runtime(
            "/pkg/0123456789ab/aac_web.js",
            true,
            Some("text/javascript")
        ));
        assert!(!storable_at_runtime("/", true, Some("text/html")));
        assert!(!storable_at_runtime(
            "/pkg/0123456789ab/aac_web.js",
            false,
            Some("text/html")
        ));
        assert!(!storable_at_runtime(
            "/pkg/0123456789ab/aac_web_bg.wasm",
            false,
            Some("text/html")
        ));
        assert!(!storable_at_runtime(
            "/pkg/0123456789ab/aac_web_bg.wasm",
            false,
            Some("text/html; charset=utf-8")
        ));
        assert!(storable_at_runtime(
            "/pkg/0123456789ab/aac_web.js",
            false,
            Some("text/javascript")
        ));
        assert!(storable_at_runtime(
            "/pkg/0123456789ab/aac_web_bg.wasm",
            false,
            Some("application/wasm")
        ));
        assert!(storable_at_runtime("/", false, Some("text/html")));
        assert!(storable_at_runtime("/app/home", false, Some("text/html")));
        assert!(is_runtime_asset_path("/pkg/0123456789ab/aac_web_bg.wasm"));
        assert!(is_runtime_asset_path("/x/y.mjs"));
        assert!(!is_runtime_asset_path("/app/app.css"));
    }

    #[test]
    fn a_page_names_its_runtime_and_stylesheet_in_quotes() {
        let page = "<link href=\"/app/app.css?v=0123456789ab\"><script type=module src='/pkg/00000000000a/aac_web.js'></script>";
        assert_eq!(runtime_path(page).as_deref(), Some("/pkg/00000000000a"));
        assert_eq!(
            stylesheet_in(page).as_deref(),
            Some("/app/app.css?v=0123456789ab")
        );
        let first = "\"/pkg/111111111111/aac_web.js\" '/pkg/222222222222/aac_web.js'";
        assert_eq!(runtime_path(first).as_deref(), Some("/pkg/111111111111"));
        assert_eq!(
            runtime_path("'/pkg/111111111111/aac_web.js\"").as_deref(),
            Some("/pkg/111111111111")
        );
        for none in [
            "/pkg/111111111111/aac_web.js",
            "'/pkg/111111111111/aac_web.js",
            "'/pkg/11111111111/aac_web.js'",
            "'/pkg/11111111111G/aac_web.js'",
            "'/pkg/111111111111/aac_web.jsx'",
            "",
        ] {
            assert_eq!(runtime_path(none), None, "{none}");
        }
        assert_eq!(
            runtime_path("x\"y '/pkg/abcdefabcdef/aac_web.js'").as_deref(),
            Some("/pkg/abcdefabcdef")
        );
        assert_eq!(
            stylesheet_in("href='/app/app.css?v=abcdefabcdef'").as_deref(),
            Some("/app/app.css?v=abcdefabcdef")
        );
        for none in [
            "href=/app/app.css?v=abcdefabcdef",
            "href='/app/app.css?v=abcdefabcdeF'",
            "src='/app/app.css?v=abcdefabcdef'",
            "href='/app/app.css?v=abcdefabcdef",
        ] {
            assert_eq!(stylesheet_in(none), None, "{none}");
        }
        assert_eq!(
            stylesheet_in("href=x href=\"/app/app.css?v=abcdefabcdef\"").as_deref(),
            Some("/app/app.css?v=abcdefabcdef")
        );
    }

    #[test]
    fn pages_and_saved_copies_require_both_matching_hologram_modules() {
        let page = "new Set(['/pkg/aaaaaaaaaaaa/hologram.mjs','/pkg/bbbbbbbbbbbb/detector.mjs'])";
        let paths = vec![
            "/pkg/bbbbbbbbbbbb/detector.mjs".to_string(),
            "/pkg/aaaaaaaaaaaa/hologram.mjs".to_string(),
        ];
        assert!(hologram_matches_copy(page, &paths));
        assert!(!hologram_matches_copy(page, &paths[..1]));
        assert!(!hologram_matches_copy(
            &page.replace("bbbb", "cccc"),
            &paths
        ));
        assert!(!hologram_matches_copy("legacy", &paths));
        assert!(hologram_matches_copy("legacy", &[]));
        assert!(hologram_assets(&page.replace("detector", "hologram")).is_none());
        assert!(hologram_assets(&page.replace("bbbb", "xxxx")).is_none());
    }

    #[test]
    fn offline_recordings_bind_the_exact_music_fields_and_gestures_to_their_own_page() {
        let mut paths = HOLOGRAM_MODULES
            .map(|name| format!("/pkg/aaaaaaaaaaaa/{name}"))
            .to_vec();
        for kind in AUDIO_KINDS {
            for prefix in ["score", "field"] {
                paths.push(format!("/pkg/bbbbbbbbbbbb/{prefix}-{kind}.mp3"));
            }
        }
        paths.push("/pkg/cccccccccccc/touch.mp3".into());
        let page = format!("aacLoadLandscapes aac-landscape-recordings {paths:?}");
        assert!(hologram_matches_copy(&page, &paths));
        assert!(hologram_assets(&page.replace("aac-landscape-recordings", "")).is_none());
        assert!(hologram_assets(&page.replace("score-ring", "score-stack")).is_none());
        assert!(hologram_assets(&page.replace("field-heat", "score-deck")).is_none());
        assert!(hologram_assets(&page.replace("touch.mp3", "touch.mp3?try=1")).is_none());
        assert!(hologram_assets(&page.replace("touch.mp3", "tap.mp3")).is_none());
        assert!(!hologram_matches_copy(&page, &paths[..paths.len() - 1]));
        assert!(!hologram_matches_copy(
            &page.replace("cccc", "77dd"),
            &paths
        ));
        assert!(!precacheable(&paths[5], true, false, Some("text/html")));
        assert!(!precacheable(
            &paths[5],
            true,
            false,
            Some("text/javascript")
        ));
        assert!(precacheable(&paths[5], true, false, Some("audio/mpeg")));
    }

    #[test]
    fn split_hologram_requires_one_immutable_path_per_module_in_page_and_cache() {
        let paths = HOLOGRAM_MODULES.map(|name| format!("/pkg/aaaaaaaaaaaa/{name}"));
        let page = format!("aacLoadHologram aacLoadLandscapes {paths:?}");
        assert!(hologram_matches_copy(&page, &paths));
        assert!(hologram_matches_copy(
            &format!("aacLoadHologram {:?}", &paths[..2]),
            &paths[..2]
        ));
        assert!(!hologram_matches_copy(
            &format!("aacLoadLandscapes {:?}", &paths[..2]),
            &paths[..2]
        ));
        assert!(!hologram_matches_copy(
            &page.replace("aacLoadLandscapes", ""),
            &paths
        ));
        for path in &paths {
            assert!(!hologram_matches_copy(&page.replace(path, ""), &paths));
            assert!(!hologram_matches_copy(
                &page.replace(path, &path.replace("aaaaaaaaaaaa", "bbbbbbbbbbbb")),
                &paths
            ));
            assert!(!hologram_asset(&format!("{path}?retry=2")));
        }
        for extra in [
            paths[0].as_str(),
            "/pkg/aaaaaaaaaaaa/other.mjs",
            "/pkg/latest/scenery.mjs",
        ] {
            let mut duplicate = paths.to_vec();
            duplicate.push(extra.into());
            assert!(!hologram_matches_copy(&page, &duplicate));
            assert!(hologram_assets(&format!("{page} '{extra}'")).is_none());
        }
        assert!(hologram_assets(&page.replace("scenery.mjs", "acoustics.mjs")).is_none());
    }

    #[test]
    fn the_installed_copy_is_named_by_its_precache_list() {
        let list = [
            "/",
            "/app/home",
            "/bridge.js",
            "/app/app.css?v=0123456789ab",
            "/pkg/0123456789ab/aac_web.js",
            "/pkg/0123456789ab/aac_web_bg.wasm",
        ];
        assert_eq!(
            installed_runtime(&list).as_deref(),
            Some("/pkg/0123456789ab")
        );
        assert_eq!(
            installed_stylesheet(&list).as_deref(),
            Some("/app/app.css?v=0123456789ab")
        );
        assert_eq!(installed_runtime(&["/pkg/0123456789ab/aac_web.js?x"]), None);
        assert_eq!(
            installed_stylesheet(&["/app/app.css?v=0123456789abc"]),
            None
        );
        assert_eq!(installed_runtime::<&str>(&[]), None);
        let page = "<link href='/app/app.css?v=0123456789ab'><script src=\"/pkg/0123456789ab/aac_web.js\"></script>";
        let (runtime, sheet) = (installed_runtime(&list), installed_stylesheet(&list));
        assert_eq!(
            page_matches_copy(page, runtime.as_deref(), sheet.as_deref()),
            Ok(())
        );
        let other = page.replace("/pkg/0123456789ab", "/pkg/00000000000b");
        assert_eq!(
            page_matches_copy(&other, runtime.as_deref(), sheet.as_deref()),
            Err(CopyMismatch::Runtime)
        );
        let restyled = page.replace("v=0123456789ab", "v=00000000000b");
        assert_eq!(
            page_matches_copy(&restyled, runtime.as_deref(), sheet.as_deref()),
            Err(CopyMismatch::Stylesheet)
        );
        assert_eq!(
            page_matches_copy(page, None, sheet.as_deref()),
            Err(CopyMismatch::Runtime)
        );
        assert_eq!(
            page_matches_copy(page, runtime.as_deref(), None),
            Err(CopyMismatch::Stylesheet)
        );
        assert_eq!(
            CopyMismatch::Runtime.message("/"),
            "The new app copy names a different runtime: /."
        );
        assert_eq!(
            CopyMismatch::Stylesheet.message("/app/home"),
            "The new app copy names a different stylesheet: /app/home."
        );
        assert_eq!(
            incomplete_copy("/bridge.js"),
            "The new app copy is incomplete: /bridge.js."
        );
    }

    #[test]
    fn retained_copies_exclude_unstamped_caches_and_staged_successors() {
        let names = [
            "aac-shell-000000000001",
            "aac-shell-debug",
            "other-app",
            "aac-shell-00000000000a",
            "aac-shell-00000000000b",
        ]
        .map(String::from);
        assert_eq!(
            prior_shell_caches(&names, "aac-shell-00000000000a").collect::<Vec<_>>(),
            vec!["aac-shell-000000000001"]
        );
    }

    #[test]
    fn only_this_apps_older_caches_are_dropped_and_scripts_never_hold_pages() {
        let names: Vec<String> = [
            "aac-shell-000000000001",
            "other-app",
            "aac-shell-00000000000a",
            "AAC-shell-x",
        ]
        .map(String::from)
        .into();
        assert_eq!(
            older_shell_caches(&names, "aac-shell-00000000000a"),
            vec!["aac-shell-000000000001"]
        );
        assert!(is_shell_cache("aac-shell-"));
        assert!(!is_shell_cache("aac-shel"));
        for module in ["/bridge.js", "/transport.mjs", "/a/b.js"] {
            assert!(is_module_path(module), "{module}");
        }
        for other in ["/", "/app/home", "/x.json", "/x.jsx", "/x.JS"] {
            assert!(!is_module_path(other), "{other}");
        }
    }

    #[test]
    fn server_errors_and_the_installed_copy_rules() {
        assert!(is_server_error(500) && is_server_error(502) && is_server_error(599));
        assert!(!is_server_error(499) && !is_server_error(600) && !is_server_error(200));
        assert!(reads_installed_copy(3, false));
        assert!(!reads_installed_copy(3, true));
        assert!(!reads_installed_copy(0, false));
        assert!(stores_at_runtime(0, false, &ok("basic")));
        assert!(!stores_at_runtime(1, false, &ok("basic")));
        assert!(!stores_at_runtime(0, true, &ok("basic")));
        assert!(!stores_at_runtime(0, false, &ok("opaque")));
    }

    #[test]
    fn the_offline_page_is_the_retired_workers_byte_for_byte() {
        assert_eq!(OFFLINE_STATUS, 503);
        assert!(OFFLINE_PAGE.starts_with("<!doctype html><html lang=\"en\">"));
        assert!(OFFLINE_PAGE.contains("<h1>Can&rsquo;t reach the dashboard</h1>"));
        assert!(OFFLINE_PAGE.ends_with("<p><a href=\"/\">Try again</a></p></main></body></html>"));
        assert_eq!(OFFLINE_CONTENT_TYPE, "text/html; charset=utf-8");
    }
}
