//! The browser half: the worker's install, activate, message and fetch handlers, run against fetch and CacheStorage.
//!
//! Step for step the retired `sw.js` (DESIGN-MOBILE.md 6.5): installing downloads the whole replacement first and
//! fails if any part fails, so the worker in charge keeps its complete copy; the new worker activates on the next
//! launch, or sooner only when the frame's "New version - Reload" asks it to (frame.rs `hand_over`); only once active,
//! with its own copy complete, does it drop the previous build's caches. Every decision is `policy.rs`.
//!
//! The JavaScript objects are reached with unchecked casts (no `instanceof`), so the node tests' fakes for fetch,
//! caches and events drive this same code.
#![allow(unsafe_code)] // wasm-bindgen's generated glue

use crate::policy::{self, Lookup, RequestFacts, ResponseFacts, Route};
use js_sys::{Array, Error, Function, Object, Promise, Reflect};
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, future_to_promise};
use web_sys::{
    Cache, CacheQueryOptions, CacheStorage, ExtendableEvent, ExtendableMessageEvent, FetchEvent,
    Request, RequestCache, RequestInit, RequestMode, Response, ResponseInit, ResponseType,
    ServiceWorkerGlobalScope, Url,
};

/// One worker generation: its cache, its precache list and the installed copy that list names.
struct Worker {
    cache: String,
    precache: Vec<String>,
    runtime: Option<String>,
    stylesheet: Option<String>,
    /// The cache this launch reads, chosen once (`launch_cache`).
    selected: RefCell<Option<Promise>>,
}

type Shared = Rc<Worker>;
type JsResult<T> = Result<T, JsValue>;

fn scope() -> ServiceWorkerGlobalScope {
    js_sys::global().unchecked_into()
}

fn caches() -> JsResult<CacheStorage> {
    scope().caches()
}

fn own_origin() -> String {
    scope().location().origin()
}

fn error(message: &str) -> JsValue {
    Error::new(message).into()
}

async fn wait(promise: Promise) -> JsResult<JsValue> {
    JsFuture::from(promise).await
}

/// A promise that never rejects (its rejection becomes `undefined`).
fn settled(promise: Promise) -> Promise {
    future_to_promise(async move { Ok(wait(promise).await.unwrap_or(JsValue::UNDEFINED)) })
}

/// Another handle to the same JavaScript object (`Request` and `Response` have their own `clone`, which copies the
/// body; this never does).
fn handle<T: Clone>(value: &T) -> T {
    value.clone()
}

fn array<'a>(items: impl IntoIterator<Item = &'a JsValue>) -> Array {
    let out = Array::new();
    for item in items {
        out.push(item);
    }
    out
}

/// `event.waitUntil(promise)`, ignoring an event that already finished: the promise still runs while the worker lives.
fn keep_alive(event: &ExtendableEvent, promise: &Promise) {
    let _ = event.wait_until(promise);
}

fn truthy(value: &JsValue) -> bool {
    value.is_truthy()
}

/// The `Content-Type` header of a response; `None` when the response, its headers or the header is missing, or the
/// headers refuse to be read.
fn content_type(response: &JsValue) -> Option<String> {
    if !truthy(response) {
        return None;
    }
    let headers = Reflect::get(response, &"headers".into()).ok()?;
    if !truthy(&headers) {
        return None;
    }
    let get = Reflect::get(&headers, &"get".into())
        .ok()
        .filter(JsValue::is_function)?;
    get.unchecked_into::<Function>()
        .call1(&headers, &"content-type".into())
        .ok()?
        .as_string()
}

fn is_html(response: &JsValue) -> bool {
    policy::is_html(content_type(response).as_deref())
}

fn kind(kind: ResponseType) -> &'static str {
    match kind {
        ResponseType::Basic => "basic",
        ResponseType::Cors => "cors",
        ResponseType::Default => "default",
        ResponseType::Error => "error",
        ResponseType::Opaque => "opaque",
        ResponseType::Opaqueredirect => "opaqueredirect",
        _ => "",
    }
}

/// Whether a fetched response may be stored (`policy::cacheable`). Headers that refuse to be read never are; headers
/// without `has`/`get` (a synthetic response) read as having neither header.
fn cacheable(response: &JsValue) -> bool {
    if !truthy(response) {
        return false;
    }
    let typed: &Response = response.unchecked_ref();
    let status = typed.status();
    let Ok(headers) = Reflect::get(response, &"headers".into()) else {
        return false;
    };
    let call = |method: &str, name: &str| -> Result<Option<JsValue>, ()> {
        if !truthy(&headers) {
            return Ok(None);
        }
        // `typeof === 'function'`, not `instanceof`: the headers may come from another realm (a test's fakes).
        match Reflect::get(&headers, &method.into()).map_err(|_| ())? {
            function if function.is_function() => function
                .unchecked_into::<Function>()
                .call1(&headers, &name.into())
                .map(Some)
                .map_err(|_| ()),
            _ => Ok(None),
        }
    };
    let Ok(set_cookie) = call("has", "set-cookie") else {
        return false;
    };
    let Ok(control) = call("get", "cache-control") else {
        return false;
    };
    let control = control.and_then(|value| value.as_string());
    policy::cacheable(&ResponseFacts {
        status,
        kind: kind(typed.type_()),
        set_cookie: set_cookie.is_some_and(|value| truthy(&value)),
        cache_control: control.as_deref(),
    })
}

fn precacheable(address: &str, response: &JsValue) -> bool {
    let typed: &Response = response.unchecked_ref();
    policy::precacheable(
        address,
        cacheable(response),
        typed.redirected(),
        content_type(response).as_deref(),
    )
}

fn facts<'a>(method: &'a str, url: &Url, pathname: &'a str) -> RequestFacts<'a> {
    RequestFacts {
        method,
        same_origin: url.origin() == own_origin(),
        pathname,
    }
}

fn no_store(request: &Request) -> bool {
    request.cache() == RequestCache::NoStore
}

fn navigates(request: &Request) -> bool {
    request.mode() == RequestMode::Navigate
}

/// An absolute address on this request's origin.
fn on_origin(pathname: &str, url: &Url) -> JsResult<String> {
    Ok(Url::new_with_base(pathname, &url.origin())?.href())
}

/// What a cache lookup is keyed by.
enum Key<'a> {
    Request(&'a Request),
    Address(&'a str),
}

async fn match_in(cache: &Cache, key: &Key<'_>, ignore_search: bool) -> JsResult<JsValue> {
    let promise = match key {
        Key::Request(request) if ignore_search => {
            let options = CacheQueryOptions::new();
            options.set_ignore_search(true);
            cache.match_with_request_and_options(request, &options)
        }
        Key::Request(request) => cache.match_with_request(request),
        Key::Address(address) => cache.match_with_str(address),
    };
    wait(promise).await
}

impl Worker {
    async fn open(&self, name: &str) -> JsResult<Cache> {
        Ok(wait(caches()?.open(name)).await?.unchecked_into())
    }

    /// Whether this build's cache holds every address of the precache list (an older build's cache may go only then).
    async fn copy_complete(&self) -> bool {
        if self.precache.is_empty() {
            return true;
        }
        let found = async {
            let cache = self.open(&self.cache).await?;
            let lookups: Array = self
                .precache
                .iter()
                .map(|a| JsValue::from(cache.match_with_str(a)))
                .collect();
            let found: Array = wait(Promise::all(&lookups)).await?.unchecked_into();
            Ok::<bool, JsValue>(found.iter().all(|entry| truthy(&entry)))
        };
        found.await.unwrap_or(false)
    }

    /// A retained older generation with its whole entry page and runtime, for a launch whose own copy is incomplete.
    async fn retained_copy(&self) -> JsResult<JsValue> {
        let names: Array = wait(caches()?.keys()).await?.unchecked_into();
        let names: Vec<String> = names.iter().filter_map(|n| n.as_string()).collect();
        for name in policy::older_shell_caches(&names, &self.cache) {
            let cache = self.open(name).await?;
            let page = wait(cache.match_with_str("/")).await?;
            if !truthy(&page) || !is_html(&page) {
                continue;
            }
            let copy = page.unchecked_ref::<Response>().clone()?;
            let html = wait(copy.text()?).await?.as_string().unwrap_or_default();
            let Some(pkg) = policy::runtime_path(&html) else {
                continue;
            };
            let script = wait(cache.match_with_str(&format!("{pkg}/aac_web.js"))).await?;
            let wasm = wait(cache.match_with_str(&format!("{pkg}/aac_web_bg.wasm"))).await?;
            if truthy(&script) && truthy(&wasm) {
                return Ok(cache.into());
            }
        }
        Ok(JsValue::UNDEFINED)
    }

    /// The cache this launch reads. Never a waiting or partial generation: if storage lost part of this copy before
    /// activation, one retained generation answers every request, its entry page and runtime included.
    fn launch_cache(self: &Shared) -> Promise {
        if self.precache.is_empty() {
            return match caches() {
                Ok(storage) => storage.open(&self.cache),
                Err(err) => Promise::reject(&err),
            };
        }
        if let Some(selected) = self.selected.borrow().as_ref() {
            return selected.clone();
        }
        let worker = self.clone();
        let selected = future_to_promise(async move {
            let chosen = async {
                if worker.copy_complete().await {
                    Ok(worker.open(&worker.cache).await?.into())
                } else {
                    worker.retained_copy().await
                }
            };
            Ok(chosen.await.unwrap_or(JsValue::UNDEFINED))
        });
        *self.selected.borrow_mut() = Some(selected.clone());
        selected
    }

    async fn match_cached(self: &Shared, key: &Key<'_>, ignore_search: bool) -> JsResult<JsValue> {
        let cache = wait(self.launch_cache()).await?;
        if !truthy(&cache) {
            return Ok(JsValue::UNDEFINED);
        }
        match_in(cache.unchecked_ref(), key, ignore_search).await
    }

    /// Any cached navigation shell: the first same-origin cached entry outside `/app` holding an HTML document.
    async fn any_cached_shell(self: &Shared) -> JsValue {
        let found = async {
            let cache = wait(self.launch_cache()).await?;
            if !truthy(&cache) {
                return Ok(JsValue::UNDEFINED);
            }
            let cache: Cache = cache.unchecked_into();
            let keys: Array = wait(cache.keys()).await?.unchecked_into();
            let origin = own_origin();
            for key in keys.iter() {
                if !truthy(&key) {
                    continue;
                }
                let request: &Request = key.unchecked_ref();
                if request.method() != "GET" {
                    continue;
                }
                let Ok(url) = Url::new(&request.url()) else {
                    continue;
                };
                if url.origin() != origin || policy::is_app_page(&url.pathname()) {
                    continue;
                }
                let response = wait(cache.match_with_request(request)).await?;
                if truthy(&response) && is_html(&response) {
                    return Ok(response);
                }
            }
            Ok::<JsValue, JsValue>(JsValue::UNDEFINED)
        };
        found.await.unwrap_or(JsValue::UNDEFINED)
    }

    async fn match_fallback(
        self: &Shared,
        request: &Request,
        url: &Url,
        lookup: &Lookup,
    ) -> JsResult<JsValue> {
        match lookup {
            Lookup::SameUrlIgnoreSearch => self.match_cached(&Key::Request(request), true).await,
            Lookup::CanonicalAppPage(pathname) | Lookup::StartUrl(pathname) => {
                let address = on_origin(pathname, url)?;
                self.match_cached(&Key::Address(&address), false).await
            }
            Lookup::AnyNavigationShell => Ok(self.any_cached_shell().await),
        }
    }

    /// A navigation's cached answer: its own entry, then the fallback lookups in order. Undefined when the cache has
    /// no shell at all.
    async fn cached_navigation(self: &Shared, request: &Request, url: &Url) -> JsValue {
        let method = request.method();
        let pathname = url.pathname();
        let lookups = policy::navigation_fallback_lookups(&facts(&method, url, &pathname));
        let mut cached = self
            .match_cached(&Key::Request(request), false)
            .await
            .unwrap_or(JsValue::UNDEFINED);
        for lookup in &lookups {
            if truthy(&cached) {
                break;
            }
            cached = self
                .match_fallback(request, url, lookup)
                .await
                .unwrap_or(JsValue::UNDEFINED);
        }
        cached
    }

    /// A navigation the network could not answer: a cached shell, and only then the bare offline page.
    async fn offline_navigation(self: &Shared, request: &Request, url: &Url) -> JsResult<JsValue> {
        let cached = self.cached_navigation(request, url).await;
        if truthy(&cached) {
            return Ok(cached);
        }
        let headers = Object::new();
        Reflect::set(
            &headers,
            &"Content-Type".into(),
            &policy::OFFLINE_CONTENT_TYPE.into(),
        )?;
        let init = ResponseInit::new();
        init.set_status(policy::OFFLINE_STATUS);
        init.set_headers(&headers);
        Ok(Response::new_with_opt_str_and_init(Some(policy::OFFLINE_PAGE), &init)?.into())
    }

    /// What the cache holds for a shell request: the entry itself, or for a navigation any cached shell.
    async fn cached_shell(self: &Shared, request: &Request) -> JsResult<JsValue> {
        if navigates(request) {
            let url = Url::new(&request.url())?;
            return Ok(self.cached_navigation(request, &url).await);
        }
        Ok(self
            .match_cached(&Key::Request(request), false)
            .await
            .unwrap_or(JsValue::UNDEFINED))
    }

    /// Stores a copy of a fetched response. The copies are cloned right away, before the original goes back to the
    /// page and its body is read (cloning later, after the cache opened, failed silently and left the cache empty).
    fn store(&self, request: &Request, response: &Response) -> JsResult<Promise> {
        let value: &JsValue = response.as_ref();
        if !(self.precache.is_empty() && !no_store(request) && cacheable(value)) {
            return Ok(Promise::resolve(&JsValue::UNDEFINED));
        }
        let copy = response.clone()?;
        let mirror = Url::new(&request.url()).ok().and_then(|url| {
            let method = request.method();
            let pathname = url.pathname();
            let request_facts = facts(&method, &url, &pathname);
            // Every page route serves the same index.html: mirror it under the start URL, so the installed app's
            // first offline launch finds a shell.
            policy::should_mirror_start_url(&request_facts, navigates(request), is_html(value))
                .then(|| on_origin(policy::START_URL_PATHNAME, &url).ok())
                .flatten()
        });
        // A separate copy per entry; the original stays with the page.
        let mirror_copy = match &mirror {
            Some(_) => Some(response.clone()?),
            None => None,
        };
        let (name, request) = (self.cache.clone(), handle(request));
        let stored = future_to_promise(async move {
            let cache: Cache = wait(caches()?.open(&name)).await?.unchecked_into();
            let puts = array([&JsValue::from(cache.put_with_request(&request, &copy))]);
            if let (Some(address), Some(second)) = (mirror, mirror_copy) {
                puts.push(&cache.put_with_str(&address, &second));
            }
            wait(Promise::all(&puts)).await
        });
        Ok(settled(stored))
    }

    /// Stores a copy and keeps the worker alive until it is stored.
    fn store_for(
        &self,
        event: &ExtendableEvent,
        request: &Request,
        response: &Response,
    ) -> JsResult<()> {
        let done = self.store(request, response)?;
        keep_alive(event, &done);
        Ok(())
    }

    /// The network answer, never aborted. A packaged worker keeps its installed generation intact; only a complete
    /// install may replace it. An unstamped development worker can still warm resources as they are read.
    fn from_network(self: &Shared, event: &ExtendableEvent, request: &Request) -> Promise {
        let fetched = scope().fetch_with_request(request);
        let (worker, event_copy, request) = (self.clone(), handle(event), handle(request));
        let network = future_to_promise(async move {
            let response: Response = wait(fetched).await?.unchecked_into();
            if !policy::is_server_error(response.status()) {
                worker.store_for(&event_copy, &request, &response)?;
            }
            Ok(response.into())
        });
        // offline: the cache answers
        keep_alive(event, &settled(network.clone()));
        network
    }

    /// Rejects after `ms`, so a slow network can give way to the cached shell.
    fn give_up_after(ms: u32) -> Promise {
        Promise::new(&mut |_resolve, reject| {
            let fire = Closure::once_into_js(move || {
                let _ = reject.call1(&JsValue::UNDEFINED, &error(policy::TOO_SLOW));
            });
            let _ = scope().set_timeout_with_callback_and_timeout_and_arguments_0(
                fire.unchecked_ref(),
                i32::try_from(ms).unwrap_or(i32::MAX),
            );
        })
    }

    /// The shell, network first so it stays in step with the server, then the cache. A navigation gives up on a
    /// slow network only when a cached shell can answer instead; with nothing cached it waits, since the bare offline
    /// page would be worse than a slow start. A server error is answered from the cache when the cache has the shell.
    async fn network_first(
        self: &Shared,
        event: &ExtendableEvent,
        request: &Request,
        timeout_ms: u32,
    ) -> JsResult<JsValue> {
        // An installed generation serves its own page and dependencies until the next complete worker activates; the
        // build probe uses no-store and must keep seeing the server.
        if policy::reads_installed_copy(self.precache.len(), no_store(request)) {
            let cached = self.cached_shell(request).await?;
            if truthy(&cached) {
                return Ok(cached);
            }
        }
        self.network_fallback(event, request, timeout_ms).await
    }

    async fn network_fallback(
        self: &Shared,
        event: &ExtendableEvent,
        request: &Request,
        timeout_ms: u32,
    ) -> JsResult<JsValue> {
        let answered = async {
            let ms = if timeout_ms > 0 && truthy(&self.cached_shell(request).await?) {
                timeout_ms
            } else {
                0
            };
            let network = self.from_network(event, request);
            let raced = if ms > 0 {
                Promise::race(&array([network.as_ref(), Self::give_up_after(ms).as_ref()]))
            } else {
                network
            };
            wait(raced).await
        };
        match answered.await {
            Ok(response) => {
                let status = response.unchecked_ref::<Response>().status();
                // A no-store check (the frame's build check) never reads the cache: a proxy 5xx must not read as the
                // server's newer build.
                if policy::is_server_error(status) && !no_store(request) {
                    let cached = self.cached_shell(request).await?;
                    return Ok(if truthy(&cached) { cached } else { response });
                }
                Ok(response)
            }
            Err(_) => {
                if no_store(request) {
                    return Err(error(policy::NETWORK_FAILED));
                }
                let cached = self.match_cached(&Key::Request(request), false).await?;
                if truthy(&cached) {
                    return Ok(cached);
                }
                if navigates(request) {
                    let url = Url::new(&request.url())?;
                    return self.offline_navigation(request, &url).await;
                }
                Err(error(policy::NOT_CACHED))
            }
        }
    }

    /// The content-addressed runtime: immutable, so the cache answers first.
    async fn cache_first(
        self: &Shared,
        event: &ExtendableEvent,
        request: &Request,
    ) -> JsResult<JsValue> {
        let cached = self.match_cached(&Key::Request(request), false).await?;
        if truthy(&cached) {
            return Ok(cached);
        }
        let response: Response = wait(scope().fetch_with_request(request))
            .await?
            .unchecked_into();
        self.store_for(event, request, &response)?;
        Ok(response.into())
    }

    fn on_fetch(self: &Shared, event: FetchEvent) {
        let request = event.request();
        let Ok(url) = Url::new(&request.url()) else {
            return;
        };
        let method = request.method();
        let pathname = url.pathname();
        let decision = policy::route(&facts(&method, &url, &pathname));
        let extendable: ExtendableEvent = handle(&event).unchecked_into();
        let worker = self.clone();
        let answer = match decision {
            // /api, /v0, /ws, non-GET and cross-origin requests are never intercepted: no respondWith.
            Route::Passthrough => return,
            Route::CacheFirst => {
                future_to_promise(async move { worker.cache_first(&extendable, &request).await })
            }
            Route::NetworkFirst => {
                let timeout = policy::navigation_timeout_ms(navigates(&request));
                future_to_promise(async move {
                    worker.network_first(&extendable, &request, timeout).await
                })
            }
        };
        let _ = event.respond_with(&answer);
    }

    /// Ask for one address of the new copy. Revalidate the HTTP cache for most assets. Reload scripts so a
    /// repaired MIME header is read from a fresh 200 instead of reusing the previous header after a 304.
    async fn precache_one(self: &Shared, cache: Cache, address: String) -> JsResult<JsValue> {
        let init = RequestInit::new();
        let cache_mode = if policy::is_script_address(&address) {
            RequestCache::Reload
        } else {
            RequestCache::NoCache
        };
        init.set_cache(cache_mode);
        let request = Request::new_with_str_and_init(&address, &init)?;
        let response = wait(scope().fetch_with_request(&request)).await?;
        if !precacheable(&address, &response) {
            return Err(error(&policy::incomplete_copy(&address)));
        }
        let typed: Response = response.unchecked_into();
        if policy::is_page_address(&address) {
            let html = wait(typed.clone()?.text()?)
                .await?
                .as_string()
                .unwrap_or_default();
            if let Err(mismatch) = policy::page_matches_copy(
                &html,
                self.runtime.as_deref(),
                self.stylesheet.as_deref(),
            ) {
                return Err(error(&mismatch.message(&address)));
            }
        }
        wait(cache.put_with_str(&address, &typed)).await
    }

    /// Install: the whole replacement, or nothing. One failure rejects the install, and the worker in charge keeps
    /// serving its own complete copy; the browser tries again on a later visit.
    async fn precache(self: &Shared) -> JsResult<JsValue> {
        if self.precache.is_empty() {
            return Ok(JsValue::UNDEFINED);
        }
        let all = async {
            let cache = self.open(&self.cache).await?;
            let downloads: Array = self
                .precache
                .iter()
                .map(|address| {
                    let (worker, cache, address) = (self.clone(), cache.clone(), address.clone());
                    JsValue::from(future_to_promise(async move {
                        worker.precache_one(cache, address).await
                    }))
                })
                .collect();
            wait(Promise::all(&downloads)).await
        };
        match all.await {
            Ok(done) => Ok(done),
            Err(failure) => {
                // A part failed: the partial copy goes (no worker uses this build's cache yet) and the install fails.
                if let Ok(storage) = caches() {
                    let _ = wait(storage.delete(&self.cache)).await;
                }
                Err(failure)
            }
        }
    }

    /// A page stored where a module belongs (an old cache can hold HTML under /bridge.js): importing it never
    /// resolves, so one online launch drops it from every shell cache, whatever this build's copy does.
    async fn drop_pages_where_modules_belong(&self) -> JsResult<()> {
        let names: Array = wait(caches()?.keys()).await?.unchecked_into();
        for name in names.iter().filter_map(|n| n.as_string()) {
            if !policy::is_shell_cache(&name) {
                continue;
            }
            let cache = self.open(&name).await?;
            let keys: Array = wait(cache.keys()).await?.unchecked_into();
            for key in keys.iter() {
                let request: &Request = key.unchecked_ref();
                let Ok(url) = Url::new(&request.url()) else {
                    continue;
                };
                if !policy::is_module_path(&url.pathname()) {
                    continue;
                }
                let response = wait(cache.match_with_request(request)).await?;
                if is_html(&response) {
                    wait(cache.delete_with_request(request)).await?;
                }
            }
        }
        Ok(())
    }

    /// Activate: the older builds' caches go only once this build's copy is complete; should the browser have dropped
    /// part of it since the install, they stay, still answering, until a later complete copy replaces them.
    async fn activate(self: &Shared) -> JsResult<JsValue> {
        let _ = self.drop_pages_where_modules_belong().await;
        if self.copy_complete().await {
            let storage = caches()?;
            let names: Array = wait(storage.keys()).await?.unchecked_into();
            let names: Vec<String> = names.iter().filter_map(|n| n.as_string()).collect();
            let drops: Array = policy::older_shell_caches(&names, &self.cache)
                .into_iter()
                .map(|name| JsValue::from(storage.delete(name)))
                .collect();
            wait(Promise::all(&drops)).await?;
        }
        wait(scope().clients().claim()).await
    }

    /// The frame's Reload: a waiting worker whose whole copy is still cached activates now; a worker already in
    /// charge ignores the message (skipWaiting changes nothing for it).
    fn on_message(self: &Shared, event: ExtendableMessageEvent) {
        let data = event.data();
        if !data.is_object() {
            return;
        }
        let kind = Reflect::get(&data, &"type".into())
            .ok()
            .and_then(|t| t.as_string());
        if kind.as_deref() != Some(policy::ACTIVATE_NOW) {
            return;
        }
        let worker = self.clone();
        let done = future_to_promise(async move {
            if worker.copy_complete().await {
                return wait(scope().skip_waiting()?).await;
            }
            Ok(JsValue::UNDEFINED)
        });
        keep_alive(event.unchecked_ref(), &done);
    }
}

fn listen(kind: &str, handler: impl FnMut(JsValue) + 'static) -> JsResult<()> {
    let closure = Closure::<dyn FnMut(JsValue)>::new(handler);
    scope().add_event_listener_with_callback(kind, closure.as_ref().unchecked_ref())?;
    closure.forget();
    Ok(())
}

/// Starts the worker for one build: `build_id` is the shell hash the build stamped into sw.js and `precache` every
/// address the installed app needs offline (empty for an unstamped development worker). Throws for a build id that is
/// not 12 lowercase hex digits, so a broken stamp never installs.
#[wasm_bindgen]
pub fn start(build_id: JsValue, precache: JsValue) -> Result<(), JsValue> {
    let cache = policy::cache_name(&build_id.as_string().unwrap_or_default()).map_err(error)?;
    let precache: Vec<String> = Array::from(&precache)
        .iter()
        .filter_map(|a| a.as_string())
        .collect();
    let worker: Shared = Rc::new(Worker {
        cache,
        runtime: policy::installed_runtime(&precache),
        stylesheet: policy::installed_stylesheet(&precache),
        precache,
        selected: RefCell::new(None),
    });
    let fetch = worker.clone();
    listen("fetch", move |event| fetch.on_fetch(event.unchecked_into()))?;
    let install = worker.clone();
    listen("install", move |event| {
        let event: ExtendableEvent = event.unchecked_into();
        let worker = install.clone();
        let _ = event.wait_until(&future_to_promise(async move { worker.precache().await }));
    })?;
    let message = worker.clone();
    listen("message", move |event| {
        message.on_message(event.unchecked_into())
    })?;
    listen("activate", move |event| {
        let event: ExtendableEvent = event.unchecked_into();
        let worker = worker.clone();
        let _ = event.wait_until(&future_to_promise(async move { worker.activate().await }));
    })?;
    Ok(())
}
