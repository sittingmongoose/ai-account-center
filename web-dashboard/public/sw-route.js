// The service worker's routing policy: which requests the worker may touch, and how.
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
  var POLICY = {
    "buildIdPattern": "^[a-f0-9]{12}$",
    "versionedPkgPattern": "^/pkg/[a-f0-9]{12}/",
    "neverCachedPatterns": [
      "^/api(/|$)",
      "^/v0(/|$)",
      "^/ws$"
    ],
    "canonicalAppPagePattern": "^/app/(home|analytics|accounts|status|scoreboard)/$",
    "appPagesPattern": "^/app(/|$)",
    "navigationTimeoutMs": 3000,
    "offlineStatus": 503,
    "startUrlPathname": "/",
    "pageAddressPattern": "^/(app/[a-z]+)?$",
    "cacheableStatus": 200,
    "cacheableTypes": [
      "basic",
      "default"
    ],
    "noStorePattern": "(?:^|,)\\s*no-store\\s*(?:,|$)",
    "cacheNamePrefix": "aac-shell-",
    "sameUrlLookup": "same-url-ignore-search",
    "startUrlLookup": "start-url",
    "anyShellLookup": "any-navigation-shell",
    "canonicalLookup": "canonical-app-page"
  };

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
