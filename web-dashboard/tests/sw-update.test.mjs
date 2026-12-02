// A new build's service worker replaces the installed app only with a whole one (review M1, Sol): it downloads every
// address of its precache list while installing, fails the install if any part fails, and drops the older build's
// cache at activation only once its own copy is complete. The real sw.js and the built worker (crates/aac-sw) run
// against fake fetch/caches (the browser kit blocks service workers); the stamp is aac-xtask's (build ui).
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import vm from 'node:vm';
import { runtimeSource, workerGlobals } from './fixtures/sw-runtime.mjs';

/** The frame page's own addresses, first in every precache list (aac-xtask ui.rs `precache_list`). */
const PAGE_ADDRESSES = ['/', '/app/home', '/app/analytics', '/app/accounts', '/app/status', '/app/scoreboard'];

/** sw.js stamped as `build ui` stamps it (ui.rs `stamped_sw`): each placeholder exactly once, replaced whole. */
function stampedSwSource(source, buildId, precache) {
	const token = '[/*__AAC_PRECACHE__*/]';
	assert.equal(source.split('__AAC_BUILD_ID__').length, 2, 'sw.js names the build id placeholder exactly once');
	assert.equal(source.split(token).length, 2, 'sw.js names the precache placeholder exactly once');
	return source.split('__AAC_BUILD_ID__').join(buildId).split(token).join(JSON.stringify(precache));
}
const publicDir = new URL('../public/', import.meta.url);
const routeSource = runtimeSource();
const ORIGIN = 'http://test';
const OLD = 'aac-shell-000000000001';
const NEW_ID = '00000000000a';
const NEW = `aac-shell-${NEW_ID}`;
const ASSETS = ['/transport.mjs', '/app/app.css?v=0123456789ab', '/pkg/0123456789ab/aac_web.js', '/pkg/0123456789ab/aac_web_bg.wasm', '/bridge.js'];
const PRECACHE = [...PAGE_ADDRESSES, ...ASSETS];

const absolute = (url) => (url.startsWith('/') ? ORIGIN + url : url);
const key = (request) => absolute(typeof request === 'string' ? request : request.url);

class FakeCache {
	constructor() {
		this.store = new Map();
	}
	async put(request, response) {
		this.store.set(key(request), response);
	}
	async match(request, opts = {}) {
		const wanted = key(request);
		if (this.store.has(wanted)) return this.store.get(wanted);
		if (opts.ignoreSearch) {
			const u = new URL(wanted);
			for (const [k, v] of this.store) {
				const ku = new URL(k);
				if (ku.origin === u.origin && ku.pathname === u.pathname) return v;
			}
		}
		return undefined;
	}
	async keys() {
		return [...this.store.keys()].map((url) => ({ url, method: 'GET' }));
	}
	async delete(request) {
		return this.store.delete(key(request));
	}
}

/** Cache storage with named caches; match reads every cache, as the browser's does. */
function fakeCaches() {
	const named = new Map();
	return {
		named,
		async open(name) {
			if (!named.has(name)) named.set(name, new FakeCache());
			return named.get(name);
		},
		async keys() {
			return [...named.keys()];
		},
		async delete(name) {
			return named.delete(name);
		},
		async match(request, opts) {
			for (const cache of named.values()) {
				const found = await cache.match(request, opts);
				if (found) return found;
			}
			return undefined;
		},
	};
}

function response(status, contentType, { redirected = false, body = '' } = {}) {
	const headers = new Headers();
	if (contentType !== undefined) headers.set('content-type', contentType);
	return { status, type: 'basic', redirected, headers, text: async () => body, clone() { return this; } };
}

/** What the server answers: the frame page at its addresses, each asset as itself. */
const served = (address) =>
	PAGE_ADDRESSES.includes(address.split('?')[0])
		? response(200, 'text/html; charset=utf-8', { body: '<link rel="stylesheet" href="/app/app.css?v=0123456789ab"><script src="/pkg/0123456789ab/aac_web.js"></script>' })
		: response(200, 'text/javascript');

class FakeRequest {
	constructor(url, init = {}) {
		this.url = absolute(url);
		this.method = 'GET';
		this.mode = init.mode ?? 'cors';
		this.cache = init.cache;
	}
}

/** The packaged worker (stamped with `precache`) in a fake worker scope over `storage`. */
function loadWorker(fetchImpl, storage, precache = PRECACHE, buildId = NEW_ID) {
	const handlers = {};
	const claimed = { count: 0 };
	const skipped = { count: 0 };
	const sandbox = {
		...workerGlobals(),
		URL, URLSearchParams, Headers, Promise, Error, setTimeout, clearTimeout,
		Request: FakeRequest,
		Response: class { constructor(body, init) { this.body = body; this.status = init?.status ?? 200; this.headers = new Headers(init?.headers); } },
		fetch: (request) => fetchImpl(request.url.slice(ORIGIN.length) || '/', request),
		caches: storage,
		clients: { claim: async () => { claimed.count++; } },
		skipWaiting: async () => { skipped.count++; },
	};
	sandbox.self = sandbox;
	sandbox.location = { origin: ORIGIN };
	sandbox.addEventListener = (type, cb) => {
		handlers[type] = cb;
	};
	const ctx = vm.createContext(sandbox);
	sandbox.importScripts = () => vm.runInContext(routeSource, ctx);
	const source = fs.readFileSync(new URL('sw.js', publicDir), 'utf8');
	vm.runInContext(precache === null ? source.replace('__AAC_BUILD_ID__', buildId) : stampedSwSource(source, buildId, precache), ctx);
	return { handlers, claimed, skipped };
}

/** Runs a lifecycle event the way the browser does: it settles with everything passed to waitUntil. */
async function lifecycle(handlers, type) {
	const waits = [];
	handlers[type]({ waitUntil: (p) => waits.push(p) });
	return Promise.all(waits);
}

async function navigate(handlers, path) {
	const event = { request: new FakeRequest(path, { mode: 'navigate' }), waitUntil() {}, respondWith(p) { this.promise = p; } };
	handlers.fetch(event);
	return event.promise;
}

/** An installed copy of the previous build: the start page and a tab, as its worker stored them. */
async function oldCopy(storage) {
	const old = await storage.open(OLD);
	await old.put('/', response(200, 'text/html', { body: '<script src="/pkg/000000000001/aac_web.js"></script>' }));
	await old.put('/pkg/000000000001/aac_web.js', response(200, 'text/javascript'));
	await old.put('/pkg/000000000001/aac_web_bg.wasm', response(200, 'application/wasm'));
	await old.put('/app/accounts', response(200, 'text/html'));
	return old;
}

test('installing downloads the whole app into the new cache, each address fresh from the server', async () => {
	// The expected list is the test's own constant: an empty page list would make the equality below
	// `deepEqual([], [])` and the loops run zero times, so both halves are pinned here first.
	assert.ok(PAGE_ADDRESSES.length >= 5, `${PAGE_ADDRESSES.length} page addresses`);
	const storage = fakeCaches();
	const asked = [];
	const { handlers } = loadWorker(async (address, request) => {
		asked.push([address, request.cache]);
		return served(address);
	}, storage);
	await lifecycle(handlers, 'install');
	assert.deepEqual(asked.map(([a]) => a).sort(), [...PRECACHE].sort());
	const scripts = new Set(['/transport.mjs', '/pkg/0123456789ab/aac_web.js', '/bridge.js']);
	for (const [address, mode] of asked) {
		assert.equal(mode, scripts.has(address) ? 'reload' : 'no-cache', address);
	}
	// The worker asked for the pages themselves, not only the assets beside them.
	for (const page of PAGE_ADDRESSES) assert.ok(asked.some(([address]) => address === page), `${page} is precached`);
	const mine = storage.named.get(NEW);
	for (const address of PRECACHE) assert.ok(await mine.match(address), `${address} is in the new copy`);
});

test('one failed, redirected or wrong-kind answer fails the install and leaves the installed copy alone', async () => {
	for (const [label, fail] of [
		['offline mid-install', () => Promise.reject(new Error('network down'))],
		['a server error', () => Promise.resolve(response(503, 'text/plain'))],
		['a missing asset redirected to the page', () => Promise.resolve(response(200, 'text/html', { redirected: true }))],
		['an asset answered with the page', () => Promise.resolve(response(200, 'text/html'))],
	]) {
		const storage = fakeCaches();
		await oldCopy(storage);
		const { handlers } = loadWorker(async (address) => (address === '/bridge.js' ? fail() : served(address)), storage);
		await assert.rejects(lifecycle(handlers, 'install'), undefined, label);
		assert.ok(storage.named.has(OLD), `${label}: the installed copy stays`);
		assert.equal(storage.named.has(NEW), false, `${label}: the partial new copy goes`);
		assert.ok(await storage.named.get(OLD).match('/'), `${label}: its start page stays`);
	}
});

test('a precached page needs a readable content-type header', async () => {
	const storage = fakeCaches();
	const { handlers } = loadWorker(async (address) => {
		const reply = served(address);
		if (address === '/app/status') {
			reply.headers.get = (name) => {
				if (name === 'content-type') throw new Error('content-type unavailable');
				return null;
			};
		}
		return reply;
	}, storage);
	await assert.rejects(lifecycle(handlers, 'install'), /incomplete: \/app\/status/);
	assert.equal(storage.named.has(NEW), false);
});

for (const [label, address, faultyResponse] of [
	['missing', '/pkg/0123456789ab/aac_web.js', () => response(200)],
	['unreadable', '/pkg/0123456789ab/aac_web.js', () => {
		const reply = response(200, 'text/javascript');
		const get = reply.headers.get.bind(reply.headers);
		reply.headers.get = (name) => {
			if (name === 'content-type') throw new Error('content-type unavailable');
			return get(name);
		};
		return reply;
	}],
	['incorrect', '/transport.mjs', () => response(200, 'text/plain')],
	['ambiguous', '/transport.mjs', () => response(200, 'text/javascript; charset=utf-8, text/plain')],
]) {
	test(`a precached script response with ${label} content type fails install and keeps the installed copy`, async () => {
		const storage = fakeCaches();
		const retained = await oldCopy(storage);
		const { handlers } = loadWorker(async (url) => url === address ? faultyResponse() : served(url), storage);
		await assert.rejects(lifecycle(handlers, 'install'), { message: `The new app copy is incomplete: ${address}.` });
		assert.deepEqual(await storage.keys(), [OLD]);
		assert.ok(await retained.match('/'));
		assert.equal((await retained.match('/pkg/000000000001/aac_web.js')).headers.get('content-type'), 'text/javascript');
	});
}

test('a page address answered with something other than the page fails the install too', async () => {
	const storage = fakeCaches();
	const { handlers } = loadWorker(async (address) => (address === '/app/status' ? response(200, 'text/javascript') : served(address)), storage);
	await assert.rejects(lifecycle(handlers, 'install'), /incomplete: \/app\/status/);
});

test('update, close the last client, then an offline launch: the new copy answers (review M1, Sol)', async () => {
	const storage = fakeCaches();
	await oldCopy(storage);
	// online: the new build's worker installs (the old one still serves this launch)
	const { handlers, claimed } = loadWorker(async (address) => served(address), storage);
	await lifecycle(handlers, 'install');
	// the last client closes; the next launch activates the new worker
	await lifecycle(handlers, 'activate');
	assert.deepEqual([...storage.named.keys()], [NEW], 'the older copy goes once the new one is whole');
	assert.equal(claimed.count, 1);
	// ... and that launch is offline
	const offline = loadWorker(async () => {
		throw new Error('offline');
	}, storage).handlers;
	for (const path of ['/', '/app/accounts', '/app/scoreboard', '/analytics']) {
		const page = await navigate(offline, path);
		assert.equal(page.status, 200, `${path} opens the app offline`);
		assert.match(page.headers.get('content-type'), /text\/html/);
	}
});

test('activation keeps the older copy while its own copy is incomplete', async () => {
	const storage = fakeCaches();
	await oldCopy(storage);
	const { handlers, claimed } = loadWorker(async (address) => served(address), storage);
	await lifecycle(handlers, 'install');
	// the browser dropped part of the new copy between install and activation
	storage.named.get(NEW).store.delete(`${ORIGIN}/pkg/0123456789ab/aac_web_bg.wasm`);
	await lifecycle(handlers, 'activate');
	assert.ok(storage.named.has(OLD), 'the last usable copy stays');
	assert.equal(claimed.count, 1, 'the new worker still takes charge');
	const offline = loadWorker(async () => {
		throw new Error('offline');
	}, storage).handlers;
	assert.equal((await navigate(offline, '/')).status, 200, 'an offline launch still finds a start page');
});

test('a page cached where a module belongs is dropped at activation, even while the older copy stays', async () => {
	// leptos-recheck1-L1: a classic-choice device that cached a page at /bridge.js sticks on Loading, because importing an
	// HTML document never resolves. One online launch drops those entries; the rest of the older copy stays usable.
	const storage = fakeCaches();
	const old = await oldCopy(storage);
	await old.put('/bridge.js', response(200, 'text/html; charset=utf-8', { body: '<!doctype html>' }));
	await old.put('/transport.mjs', response(200, 'text/html', { body: '<!doctype html>' }));
	await old.put('/pkg/000000000001/aac_web.js', response(200, 'text/javascript'));
	const { handlers } = loadWorker(async (address) => served(address), storage);
	await lifecycle(handlers, 'install');
	// the browser dropped part of the new copy, so the older one stays and is the one a launch reads
	storage.named.get(NEW).store.delete(`${ORIGIN}/pkg/0123456789ab/aac_web_bg.wasm`);
	await lifecycle(handlers, 'activate');
	assert.ok(storage.named.has(OLD), 'the older copy stays while the new one is incomplete');
	assert.equal(await old.match('/bridge.js'), undefined, 'the page under /bridge.js is gone');
	assert.equal(await old.match('/transport.mjs'), undefined, 'the page under a module is gone');
	assert.ok(await old.match('/pkg/000000000001/aac_web.js'), 'a real module is kept');
});

test('the module sweep reads the HTML kind in any letter case and stays inside the shell caches', async () => {
	// Round 2: a case-sensitive `text/html` check kept a poisoned entry alive under `Text/HTML`, and the
	// sweep opened and edited caches this worker never wrote.
	const storage = fakeCaches();
	const old = await oldCopy(storage);
	await old.put('/bridge.js', response(200, 'Text/HTML; charset=utf-8', { body: '<!doctype html>' }));
	await old.put('/transport.mjs', response(200, 'text/javascript', { body: 'export const frame = 0;' }));
	const foreign = await storage.open('some-other-app-cache');
	await foreign.put('/bridge.js', response(200, 'text/html', { body: '<!doctype html>' }));
	const { handlers } = loadWorker(async (address) => served(address), storage);
	await lifecycle(handlers, 'install');
	// the browser dropped part of the new copy, so the older one stays and is the one a launch reads
	storage.named.get(NEW).store.delete(`${ORIGIN}/pkg/0123456789ab/aac_web_bg.wasm`);
	await lifecycle(handlers, 'activate');
	assert.ok(storage.named.has(OLD), 'the older copy stays while the new one is incomplete');
	assert.equal(await old.match('/bridge.js'), undefined, 'uppercase HTML under a module address goes');
	assert.ok(await old.match('/transport.mjs'), 'a real module is kept');
	assert.ok(await foreign.match('/bridge.js'), 'a cache this worker never wrote is untouched');
});

test('an unstamped worker (a fixture or dev server) keeps the previous behaviour', async () => {
	const storage = fakeCaches();
	await oldCopy(storage);
	const asked = [];
	const { handlers } = loadWorker(async (address) => {
		asked.push(address);
		return served(address);
	}, storage, null);
	await lifecycle(handlers, 'install');
	assert.deepEqual(asked, [], 'nothing to download');
	await lifecycle(handlers, 'activate');
	assert.equal(storage.named.has(OLD), false);
});


test('a different build cannot overwrite a complete installed generation during ordinary fetches', async () => {
 const storage = fakeCaches();
 let upgrading = false;
 const old = loadWorker(async address => upgrading
   ? response(200, address.endsWith('.mjs') ? 'text/javascript' : 'text/html', { body: address.endsWith('.mjs') ? 'new controller' : '<script src="/pkg/ffffffffffff/aac_web.js"></script>' })
   : served(address), storage);
 await lifecycle(old.handlers, 'install');
 const before = new Map(storage.named.get(NEW).store);
 upgrading = true;
 for (const path of ['/', '/analytics', '/transport.mjs']) await navigate(old.handlers, path);
 assert.match(await (await navigate(old.handlers, '/')).text(), /0123456789ab/, 'the installed entry keeps serving until activation');
 // Fetch waitUntil writes would have completed by here.
 await new Promise(resolve => setTimeout(resolve, 0));
 assert.deepEqual(storage.named.get(NEW).store, before, 'the entry page, frame and mutable dependencies stay together');
 const offline = loadWorker(async () => { throw new Error('offline'); }, storage);
 assert.match(await (await navigate(offline.handlers, '/')).text(), /0123456789ab/);
});

test('an install refuses entry HTML naming another runtime even when every download returns 200', async () => {
 const storage = fakeCaches();
 const worker = loadWorker(async address => address === '/'
   ? response(200, 'text/html', { body: '<script src="/pkg/ffffffffffff/aac_web.js"></script>' })
   : served(address), storage);
 await assert.rejects(lifecycle(worker.handlers, 'install'), /incomplete|runtime/);
 assert.equal(storage.named.has(NEW), false);
});

test('all supported app trailing-slash aliases open offline; unknown app paths remain refused', async () => {
 const storage = fakeCaches();
 const worker = loadWorker(async address => served(address), storage);
 await lifecycle(worker.handlers, 'install');
 const offline = loadWorker(async () => { throw new Error('offline'); }, storage);
 for (const path of PAGE_ADDRESSES.filter(p => p.startsWith('/app/'))) {
   assert.equal((await navigate(offline.handlers, path + '/?e2e')).status, 200, path);
 }
 for (const path of ['/app/x', '/app/accounts//', '/app/pkg/x.wasm']) {
   assert.equal((await navigate(offline.handlers, path)).status, 503, path);
 }
});

test('a waiting partial cache never supplies entries to the active generation', async () => {
 const storage = fakeCaches();
 const staged = await storage.open('aac-shell-00000000000b');
 await staged.put('/', response(200, 'text/html', { body: '<script src="/pkg/ffffffffffff/aac_web.js"></script>' }));
 const active = loadWorker(async address => served(address), storage);
 await lifecycle(active.handlers, 'install');
 const offline = loadWorker(async () => { throw new Error('offline'); }, storage);
 const page = await navigate(offline.handlers, '/');
 assert.match(await page.text(), /0123456789ab/);
 assert.doesNotMatch(await page.text(), /ffffffffffff/);
});


test('an install refuses another stylesheet fingerprint even when the wasm runtime is unchanged', async () => {
 const storage = fakeCaches();
 const worker = loadWorker(async address => address === '/'
   ? response(200, 'text/html', { body: '<link rel="stylesheet" href="/app/app.css?v=ffffffffffff"><script src="/pkg/0123456789ab/aac_web.js"></script>' })
   : served(address), storage);
 await assert.rejects(lifecycle(worker.handlers, 'install'), /stylesheet|incomplete/);
 assert.equal(storage.named.has(NEW), false);
});


// The frame's Reload (frame.rs hand_over, 2026-11-19): the old worker stays in charge while a page is open and answers
// a plain reload with the old build, so the "New version" notice came back after every Reload. The page asks the
// waiting worker to take over; nothing else may.

/** Posts a message to the worker the way the browser does: it settles with everything passed to waitUntil. */
async function message(handlers, data) {
	const waits = [];
	handlers.message({ data, waitUntil: (p) => waits.push(p) });
	return Promise.all(waits);
}

test('Reload: a waiting worker with its whole copy takes over when the page asks, and only then drops the old copy', async () => {
	const storage = fakeCaches();
	await oldCopy(storage);
	const { handlers, claimed, skipped } = loadWorker(async (address) => served(address), storage);
	await lifecycle(handlers, 'install');
	assert.equal(skipped.count, 0, 'an install alone waits for the next launch');
	assert.ok(storage.named.has(OLD), 'the installed copy stays while the new one waits');
	await message(handlers, { type: 'activate-now' });
	assert.equal(skipped.count, 1, 'the page asked: the waiting worker activates now');
	// the browser then activates it: the old copy goes once the new one is whole, and the open pages are claimed
	await lifecycle(handlers, 'activate');
	assert.deepEqual([...storage.named.keys()], [NEW]);
	assert.equal(claimed.count, 1, 'the open page gets its controllerchange and reloads onto the new build');
});

test('Reload: a waiting worker whose copy lost a part does not take over', async () => {
	const storage = fakeCaches();
	await oldCopy(storage);
	const { handlers, skipped } = loadWorker(async (address) => served(address), storage);
	await lifecycle(handlers, 'install');
	storage.named.get(NEW).store.delete(`${ORIGIN}/pkg/0123456789ab/aac_web_bg.wasm`);
	await message(handlers, { type: 'activate-now' });
	assert.equal(skipped.count, 0, 'the worker in charge keeps serving its complete copy');
	assert.ok(storage.named.has(OLD));
});

test('Reload: any other message never activates a waiting worker', async () => {
	const storage = fakeCaches();
	const { handlers, skipped } = loadWorker(async (address) => served(address), storage);
	await lifecycle(handlers, 'install');
	for (const data of [undefined, null, 'activate-now', { type: 'activate' }, { type: 'skip-waiting' }, {}]) {
		await message(handlers, data);
	}
	assert.equal(skipped.count, 0);
});

test('a plain fetch or reload never activates a waiting worker', async () => {
	const storage = fakeCaches();
	await oldCopy(storage);
	const { handlers, skipped } = loadWorker(async (address) => served(address), storage);
	await lifecycle(handlers, 'install');
	// navigations (a reload is one), the frame's no-store build check, and cache-first runtime reads
	for (const path of ['/', '/app/home', '/app/accounts', '/analytics']) await navigate(handlers, path);
	for (const [path, cache] of [['/app/home', 'no-store'], ['/pkg/0123456789ab/aac_web.js', undefined], ['/transport.mjs', undefined]]) {
		const event = { request: new FakeRequest(path, { cache }), waitUntil() {}, respondWith(p) { this.promise = p; } };
		handlers.fetch(event);
		await event.promise;
	}
	await new Promise((resolve) => setTimeout(resolve, 0));
	assert.equal(skipped.count, 0, 'only the page\'s explicit request hands over');
	assert.ok(storage.named.has(OLD), 'and the installed copy stays');
});

test('the worker calls skipWaiting in one place: the activate-now message', () => {
	// The worker is Rust now (crates/aac-sw/src/worker.rs); sw.js only loads it and never calls skipWaiting itself.
	const strip = (text) => text.replace(/\/\/.*$/gm, '').replace(/\/\*[\s\S]*?\*\//g, '');
	const entry = strip(fs.readFileSync(new URL('sw.js', publicDir), 'utf8'));
	assert.equal((entry.match(/skipWaiting/g) ?? []).length, 0);
	const code = strip(fs.readFileSync(new URL('../../crates/aac-sw/src/worker.rs', import.meta.url), 'utf8'));
	const calls = code.match(/skip_waiting\s*\(/g) ?? [];
	assert.equal(calls.length, 1);
	const handler = code.slice(code.indexOf('fn on_message('));
	const end = handler.search(/\n {4}(async )?fn |\n}\n/);
	assert.ok(code.indexOf('fn on_message(') >= 0 && end > 0 && handler.indexOf('skip_waiting(') < end);
	assert.match(handler.slice(0, handler.indexOf('skip_waiting(')), /policy::ACTIVATE_NOW/);
});
