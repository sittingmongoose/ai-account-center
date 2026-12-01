// The app shell's service worker (DESIGN-MOBILE.md 6.5): offline and fast start.
// scripts/build-ui.js stamps BUILD_ID (a hash of the shell inputs) and PRECACHE (every address the app needs offline:
// its page addresses and every packaged asset) into the packaged copy; any shell change then installs a new worker.
// Installing downloads the whole replacement first: if any part fails, the install fails and the worker in charge,
// with its cache, stays. The new worker activates on the next launch, or sooner only when the person presses the
// frame's "New version · Reload" (frame.rs `hand_over`: it asks the waiting worker, whose install completed, to take
// over, then reloads once). Nothing else calls skipWaiting: a fetch or a plain reload never switches builds. Only once
// active, with its own copy complete, does it drop the previous build's caches, so the installed app always has one
// usable copy offline (review M1). The routing policy is Rust-owned (crates/aac-xtask/src/sw_route.rs) and written
// into sw-route.js by the build; this file only runs those rules against fetch/cache. The installed copy is
// immutable: ordinary network reads never change it.
importScripts('./sw-route.js');

var BUILD_ID = '__AAC_BUILD_ID__';
var CACHE = AacSwRoute.cacheName(BUILD_ID);
var PRECACHE = [/*__AAC_PRECACHE__*/];

// First visit while offline: neither the network nor the cache has the shell.
// Once the app has loaded, the in-app Offline screen (phase 5) takes over.
var OFFLINE_PAGE =
  '<!doctype html><html lang="en"><head><meta charset="utf-8">' +
  '<meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover">' +
  '<meta name="mobile-web-app-capable" content="yes">' +
  '<meta name="apple-mobile-web-app-capable" content="yes">' +
  '<meta name="apple-mobile-web-app-status-bar-style" content="black-translucent">' +
  '<meta name="theme-color" media="(prefers-color-scheme: light)" content="#ECF0F3">' +
  '<meta name="theme-color" media="(prefers-color-scheme: dark)" content="#0C1217">' +
  '<title>AI Account Center</title>' +
  '<style>html,body{margin:0;height:100%}body{display:flex;align-items:center;justify-content:center;' +
  'background:#ECF0F3;color:#15202B;font:15px/1.5 system-ui,sans-serif;text-align:center}' +
  '@media (prefers-color-scheme:dark){body{background:#0C1217;color:#E6EBF0}}' +
  'body::before,body::after{content:"";position:fixed;top:0;left:0;right:0;pointer-events:none;z-index:2147483646;box-sizing:border-box}' +
  'body::before{height:max(env(safe-area-inset-top,0px),var(--safe-top,0px));background:#0C1217}' +
  'body::after{height:184px;border-style:solid;border-color:#0C1217;border-width:0 env(safe-area-inset-right,0px) 0 env(safe-area-inset-left,0px)}' +
  'main{padding:calc(24px + env(safe-area-inset-top,0px)) calc(24px + env(safe-area-inset-right,0px)) calc(24px + env(safe-area-inset-bottom,0px)) calc(24px + env(safe-area-inset-left,0px))}a{color:#2552CC}</style></head><body><main>' +
  '<h1>Can&rsquo;t reach the dashboard</h1>' +
  '<p>The app shell has not been downloaded yet, and there is no connection.</p>' +
  '<p><a href="/">Try again</a></p></main></body></html>';

// The network answer is never aborted. A packaged worker keeps its installed generation intact; only a complete
// install may replace it. An unstamped development worker can still warm resources as they are read.
function fromNetwork(event, request) {
  var network = fetch(request).then(function (response) {
    if (response.status < 500 || response.status > 599) storeFor(event, request, response);
    return response;
  });
  try {
    event.waitUntil(
      network.catch(function () {
        // offline: the cache answers
      })
    );
  } catch {
    // The event already finished; the fetch still runs while the worker lives.
  }
  return network;
}

/** Rejects after `ms`, so a slow network can give way to the cached shell. */
function giveUpAfter(ms) {
  return new Promise(function (resolve, reject) {
    setTimeout(function () {
      reject(new Error('The network was too slow; the cached shell answers.'));
    }, ms);
  });
}

// Stores a copy of a fetched response. The copies are cloned right away, before
// the original goes back to the page and its body is read; cloning later, after
// the cache opened, failed silently and left the cache empty.
function store(request, response) {
  if (PRECACHE.length > 0 || request.cache === 'no-store' || !AacSwRoute.cacheable(response))
    return Promise.resolve();
  var copy = response.clone();
  var mirror = null;
  try {
    var url = new URL(request.url);
    if (
      AacSwRoute.shouldMirrorStartUrl(
        {
          method: request.method,
          sameOrigin: url.origin === self.location.origin,
          pathname: url.pathname,
          isNavigation: request.mode === 'navigate',
        },
        response
      )
    ) {
      // Every page route serves the same index.html: mirror it under the
      // start URL, so the installed app's first offline launch finds a shell.
      mirror = new URL(AacSwRoute.START_URL_PATHNAME, url.origin).toString();
    }
  } catch {
    mirror = null;
  }
  // A separate copy per entry; the original stays with the page.
  var mirrorCopy = mirror ? response.clone() : null;
  return caches
    .open(CACHE)
    .then(function (cache) {
      var puts = [cache.put(request, copy)];
      if (mirror) puts.push(cache.put(mirror, mirrorCopy));
      return Promise.all(puts);
    })
    .catch(function () {});
}

// Keeps the worker alive until the copy is stored.
function storeFor(event, request, response) {
  var done = store(request, response);
  try {
    event.waitUntil(done);
  } catch {
    // The event already finished; the store still runs while the worker lives.
  }
}

// A packaged copy's runtime is already named by its precache addresses and entry HTML.
function runtimePath(html) {
  var found = /["'](\/pkg\/[a-f0-9]{12})\/aac_web\.js["']/.exec(html);
  return found ? found[1] : null;
}

var installedRuntime = PRECACHE.map(function (address) {
  var found = /^(\/pkg\/[a-f0-9]{12})\/aac_web\.js$/.exec(address);
  return found ? found[1] : null;
}).filter(Boolean)[0];
var installedStylesheet = PRECACHE.filter(function (address) {
  return /^\/app\/app\.css\?v=[a-f0-9]{12}$/.test(address);
})[0];
var selectedCache;

// Never read a waiting/partial generation through CacheStorage.match. If storage lost part of our copy before
// activation, use one retained generation for every request, including its entry page and runtime.
function launchCache() {
  if (PRECACHE.length === 0) return caches.open(CACHE);
  if (selectedCache) return selectedCache;
  selectedCache = copyComplete().then(function (complete) {
    if (complete) return caches.open(CACHE);
    return caches.keys().then(function (names) {
      var chain = Promise.resolve(undefined);
      names.filter(function (name) {
        return name !== CACHE && name.indexOf('aac-shell-') === 0;
      }).forEach(function (name) {
        chain = chain.then(function (found) {
          if (found) return found;
          return caches.open(name).then(function (cache) {
            return cache.match('/').then(function (page) {
              if (!page || !AacSwRoute.isHtmlDocument(page)) return undefined;
              return page.clone().text().then(function (html) {
                var pkg = runtimePath(html);
                if (!pkg) return undefined;
                return Promise.all([cache.match(pkg + '/aac_web.js'), cache.match(pkg + '/aac_web_bg.wasm')])
                  .then(function (parts) { return parts.every(Boolean) ? cache : undefined; });
              });
            });
          });
        });
      });
      return chain;
    });
  }).catch(function () { return undefined; });
  return selectedCache;
}

function matchCached(request, options) {
  return launchCache().then(function (cache) {
    return cache ? cache.match(request, options) : undefined;
  });
}

// A navigation's cached answer: its own entry, then the pure fallback lookups in
// order (same URL ignoring the query, the start-URL shell, any cached navigation
// shell). Undefined when the cache has no shell at all.
function cachedNavigation(request, url) {
  var lookups = AacSwRoute.navigationFallbackLookups({
    method: request.method,
    sameOrigin: url.origin === self.location.origin,
    pathname: url.pathname,
  });
  var chain = matchCached(request).catch(function () {
    return undefined;
  });
  lookups.forEach(function (lookup) {
    chain = chain.then(function (cached) {
      if (cached) return cached;
      return matchFallback(request, url, lookup).catch(function () {
        return undefined;
      });
    });
  });
  return chain;
}

// A navigation the network could not answer: a cached shell, and only then the
// bare offline page.
function offlineNavigation(request, url) {
  return cachedNavigation(request, url).then(function (cached) {
    if (cached) return cached;
    return new Response(OFFLINE_PAGE, {
      status: AacSwRoute.OFFLINE_STATUS,
      headers: { 'Content-Type': 'text/html; charset=utf-8' },
    });
  });
}

function matchFallback(request, url, lookup) {
  if (!lookup) return Promise.resolve(undefined);
  if (lookup.lookup === 'same-url-ignore-search') {
    return matchCached(request, { ignoreSearch: true });
  }
  if (lookup.lookup === 'canonical-app-page') {
    return matchCached(new URL(lookup.pathname, url.origin).toString());
  }
  if (lookup.lookup === 'start-url') {
    return matchCached(new URL(lookup.pathname || '/', url.origin).toString());
  }
  if (lookup.lookup === 'any-navigation-shell') {
    return anyCachedShell();
  }
  return Promise.resolve(undefined);
}

// Any cached navigation shell: the first same-origin cached entry holding an
// HTML document. Every page route serves the same index.html, so any one of
// them shows the in-app Offline card; subresources never qualify.
function anyCachedShell() {
  return launchCache()
    .then(function (cache) {
      if (!cache) return undefined;
      return cache.keys().then(function (keys) {
        var documents = keys.filter(function (key) {
          if (!key || key.method !== 'GET') return false;
          var keyUrl;
          try {
            keyUrl = new URL(key.url);
          } catch {
            return false;
          }
          // the /app pages (the Status iframe's Leptos pages) are documents too, never the shell
          return keyUrl.origin === self.location.origin && !AacSwRoute.isAppPage(keyUrl.pathname);
        });
        var chain = Promise.resolve(undefined);
        documents.forEach(function (key) {
          chain = chain.then(function (found) {
            if (found) return found;
            return cache.match(key).then(function (response) {
              if (response && AacSwRoute.isHtmlDocument(response)) return response;
              return undefined;
            });
          });
        });
        return chain;
      });
    })
    .catch(function () {
      return undefined;
    });
}

// What the cache holds for a shell request: the entry itself, or for a
// navigation any cached shell. Undefined when nothing can answer.
function cachedShell(request) {
  if (request.mode === 'navigate') return cachedNavigation(request, new URL(request.url));
  return matchCached(request).catch(function () {
    return undefined;
  });
}

// The shell (index.html, bridge.js, *.mjs, fonts, icons, page routes): the
// network first, so the shell stays in step with the server, then the cache.
// A navigation gives up on a slow network only when a cached shell can answer
// instead; with nothing cached it waits, since the bare offline page would be
// worse than a slow start. A server error (a proxy's 502 while the dashboard
// restarts) is answered from the cache too when the cache has the shell.
function networkFirst(event, request, timeoutMs) {
  // An installed generation serves its own page and dependencies until the next complete worker activates.
  // This also prevents a slow navigation's cached old entry from importing newer network controllers. The build
  // probe explicitly uses no-store and must continue to see the server, even while the installed app stays put.
  if (PRECACHE.length > 0 && request.cache !== 'no-store') {
    return cachedShell(request).then(function (cached) {
      return cached || networkFallback(event, request, timeoutMs);
    });
  }
  return networkFallback(event, request, timeoutMs);
}

function networkFallback(event, request, timeoutMs) {
  var waited =
    timeoutMs > 0
      ? cachedShell(request).then(function (cached) {
          return cached ? timeoutMs : 0;
        })
      : Promise.resolve(0);
  return waited
    .then(function (ms) {
      var network = fromNetwork(event, request);
      return ms > 0 ? Promise.race([network, giveUpAfter(ms)]) : network;
    })
    .then(
      function (response) {
        if (response.status >= 500 && response.status <= 599) {
          // A no-store check (the frame's build check) never reads the cache: a proxy 5xx
          // must not read as the server's newer build.
          if (request.cache === 'no-store') return response;
          return cachedShell(request).then(function (cached) {
            return cached || response;
          });
        }
        return response;
      },
      function () {
        if (request.cache === 'no-store') throw new Error('The network could not answer.');
        return matchCached(request).then(function (cached) {
          if (cached) return cached;
          if (request.mode === 'navigate') {
            return offlineNavigation(request, new URL(request.url));
          }
          throw new Error('The app shell is not cached yet.');
        });
      }
    );
}

// The content-addressed runtime: immutable, so the cache answers first.
function cacheFirst(event, request) {
  return matchCached(request).then(function (cached) {
    if (cached) return cached;
    return fetch(request).then(function (response) {
      storeFor(event, request, response);
      return response;
    });
  });
}

self.addEventListener('fetch', function (event) {
  var request = event.request;
  var url;
  try {
    url = new URL(request.url);
  } catch {
    return;
  }
  var decision = AacSwRoute.route({
    method: request.method,
    sameOrigin: url.origin === self.location.origin,
    pathname: url.pathname,
  });
  if (decision === 'cache-first') {
    event.respondWith(cacheFirst(event, request));
  } else if (decision === 'network-first') {
    event.respondWith(
      networkFirst(event, request, AacSwRoute.navigationTimeoutMs(request.mode === 'navigate'))
    );
  }
  // 'passthrough': /api, /v0, /ws, non-GET and cross-origin requests are never
  // intercepted, so no respondWith here.
});

// Install: the whole replacement, or nothing. Each address is asked for fresh from the server (`no-cache`: the HTTP
// cache may answer only after the server confirms it) and must come back as what it is (precacheable): a page address
// as the frame page, an asset as itself, never a redirect to the page. One failure rejects the install, and the
// worker in charge keeps serving its own complete copy; the browser tries again on a later visit.
function precache() {
  if (PRECACHE.length === 0) return Promise.resolve();
  return caches.open(CACHE).then(function (cache) {
    return Promise.all(
      PRECACHE.map(function (address) {
        return fetch(new Request(address, { cache: 'no-cache' })).then(function (response) {
          if (!AacSwRoute.precacheable(address, response))
            throw new Error('The new app copy is incomplete: ' + address + '.');
          if (AacSwRoute.isHtmlDocument(response)) {
            return response.clone().text().then(function (html) {
              if (!installedRuntime || runtimePath(html) !== installedRuntime)
                throw new Error('The new app copy names a different runtime: ' + address + '.');
              var css = /href=["'](\/app\/app\.css\?v=[a-f0-9]{12})["']/.exec(html);
              if (!installedStylesheet || !css || css[1] !== installedStylesheet)
                throw new Error('The new app copy names a different stylesheet: ' + address + '.');
              return cache.put(address, response);
            });
          }
          return cache.put(address, response);
        });
      })
    );
  }).catch(function (error) {
    // A part failed: the partial copy goes (no worker uses this build's cache yet: a new stamp, a new cache) and the
    // install fails.
    var fail = function () {
      throw error;
    };
    return caches.delete(CACHE).then(fail, fail);
  });
}

self.addEventListener('install', function (event) {
  event.waitUntil(precache());
});

/** Whether this build's cache holds every address of PRECACHE (an older build's cache may go only then). */
function copyComplete() {
  if (PRECACHE.length === 0) return Promise.resolve(true);
  return caches
    .open(CACHE)
    .then(function (cache) {
      return Promise.all(
        PRECACHE.map(function (address) {
          return cache.match(address);
        })
      );
    })
    .then(function (found) {
      return found.every(Boolean);
    })
    .catch(function () {
      return false;
    });
}

// The frame's Reload (frame.rs `hand_over`, 2026-11-19): while any page is open the old worker stays in charge and
// answers a plain reload with its own build, so the "New version" notice came back after every Reload. The page asks
// this worker, waiting with its install done, to activate now; it does so only when its whole copy is still in its
// cache. Activation then drops the older caches and claims the open pages (below); the page reloads once on
// `controllerchange`. A worker already in charge ignores the message (skipWaiting changes nothing for it).
self.addEventListener('message', function (event) {
  var data = event.data;
  if (!data || data.type !== 'activate-now') return;
  var done = copyComplete().then(function (complete) {
    if (complete) return self.skipWaiting();
    return undefined;
  });
  try {
    event.waitUntil(done);
  } catch {
    // An event without waitUntil: the promise still runs while the worker lives.
  }
});

// A page stored where a module belongs: an old cache can hold HTML under /bridge.js (a classic-choice device that
// cached a page at the module's address). Importing an HTML document never resolves, so the app stays on Loading until
// the entry is gone; one online launch drops it here, whatever this build's copy does. Only this app's own shell
// caches are swept (as everywhere else in this worker), and the HTML kind is read by the worker's own classifier, so
// `Text/HTML` counts too.
function dropPagesWhereModulesBelong() {
  return caches.keys().then(function (names) {
    return Promise.all(
      names
        .filter(function (name) {
          return name.indexOf('aac-shell-') === 0;
        })
        .map(function (name) {
          return caches.open(name).then(function (cache) {
            return cache.keys().then(function (keys) {
              return Promise.all(
                keys.map(function (request) {
                  try {
                    if (!/\.(?:m?js)$/.test(new URL(request.url).pathname)) return undefined;
                  } catch {
                    return undefined;
                  }
                  return cache.match(request).then(function (response) {
                    if (!AacSwRoute.isHtmlDocument(response)) return undefined;
                    return cache.delete(request);
                  });
                })
              );
            });
          });
        })
    );
  });
}

// Activate (the next launch, or the frame's Reload above): the older builds' caches go only once this build's copy is complete. Should the browser
// have dropped part of it since the install, they stay, still answering the offline fallbacks (caches.match reads
// every cache), until a later build's complete copy replaces them.
self.addEventListener('activate', function (event) {
  event.waitUntil(
    dropPagesWhereModulesBelong()
      .catch(function () {
        return undefined;
      })
      .then(copyComplete)
      .then(function (complete) {
        if (!complete) return undefined;
        return caches.keys().then(function (names) {
          return Promise.all(
            names
              .filter(function (name) {
                return name !== CACHE && name.indexOf('aac-shell-') === 0;
              })
              .map(function (name) {
                return caches.delete(name);
              })
          );
        });
      })
      .then(function () {
        return self.clients.claim();
      })
  );
});
