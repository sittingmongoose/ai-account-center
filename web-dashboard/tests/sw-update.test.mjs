import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import vm from 'node:vm';
import { runtimeSource, workerGlobals } from './fixtures/sw-runtime.mjs';

const PAGE_ADDRESSES = ['/', '/app/home', '/app/analytics', '/app/accounts', '/app/status', '/app/scoreboard'];

function stampedSwSource(source, buildId, precache, page) {
	const stamps = { __AAC_BUILD_ID__: buildId, '[/*__AAC_PRECACHE__*/]': JSON.stringify(precache), __AAC_PAGE_ID__: page };
	for (const [token, stamp] of Object.entries(stamps)) {
		assert.equal(source.split(token).length, 2, `sw.js names ${token} exactly once`);
		source = source.replace(token, () => stamp);
	}
	return source;
}
const publicDir = new URL('../public/', import.meta.url);
const routeSource = runtimeSource();
const ORIGIN = 'http://test';
const OLD = 'aac-shell-000000000001';
const NEW_ID = '00000000000a';
const NEW = `aac-shell-${NEW_ID}`;
const ASSETS = ['/transport.mjs', '/app/app.css?v=0123456789ab', '/pkg/0123456789ab/aac_web.js', '/pkg/0123456789ab/aac_web_bg.wasm', '/bridge.js'];
const PRECACHE = [...PAGE_ADDRESSES, ...ASSETS];
const PAGE_ID = 'aaaaaaaaaaaa';

const absolute = (url) => (url.startsWith('/') ? ORIGIN + url : url);
const key = (request) => absolute(typeof request === 'string' ? request : request.url);

class FakeCache {
	constructor(admit = () => {}) {
		this.store = new Map();
		this.admit = admit;
	}
	async put(request, response) {
		this.admit(response.size - (this.store.get(key(request))?.size ?? 0));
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

function fakeCaches(limit = Infinity) {
	const named = new Map();
	const used = () => [...named.values()].flatMap((cache) => [...cache.store.values()]).reduce((sum, { size }) => sum + size, 0);
	const admit = (more) => {
		if (used() + more > limit) throw Object.assign(new Error('Quota exceeded.'), { name: 'QuotaExceededError' });
	};
	return {
		named,
		used,
		async open(name) {
			if (!named.has(name)) named.set(name, new FakeCache(admit));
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
	const bytes = Buffer.from(body);
	return {
		status, ok: status >= 200 && status < 300, type: 'basic', redirected, headers, size: bytes.length,
		text: async () => bytes.toString(), arrayBuffer: async () => new Uint8Array(bytes).buffer, clone() { return this; },
	};
}

const served = (address) =>
	PAGE_ADDRESSES.includes(address.split('?')[0])
		? response(200, 'text/html; charset=utf-8', { body: `<link rel="stylesheet" href="/app/app.css?v=0123456789ab"><script src="/pkg/0123456789ab/aac_web.js" data-aac-page="${PAGE_ID}"></script>` })
		: response(200, 'text/javascript');

class FakeRequest {
	constructor(url, init = {}) {
		this.url = absolute(url);
		this.method = 'GET';
		this.mode = init.mode ?? 'cors';
		this.cache = init.cache;
		this.signal = init.signal;
	}
}

function loadWorker(fetchImpl, storage, precache = PRECACHE, buildId = NEW_ID, page = PAGE_ID, windows = ['the only tab']) {
	const handlers = {};
	const claimed = { count: 0 };
	const skipped = { count: 0 };
	const sandbox = {
		...workerGlobals(),
		URL, URLSearchParams, Headers, Promise, Error, setTimeout, clearTimeout,
		Request: FakeRequest,
		Response: function (body, init) {
			return { ...response(init?.status ?? 200, undefined, { body }), body, headers: new Headers(init?.headers) };
		},
		fetch: (request) => fetchImpl(request.url.slice(ORIGIN.length) || '/', request),
		caches: storage,
		clients: { claim: async () => { claimed.count++; }, matchAll: async () => windows.map((id) => ({ id })) },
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
	vm.runInContext(precache === null ? source.replace('__AAC_BUILD_ID__', buildId) : stampedSwSource(source, buildId, precache, page), ctx);
	return { handlers, claimed, skipped };
}

async function lifecycle(handlers, type) {
	const waits = [];
	handlers[type]({ waitUntil: (p) => waits.push(p) });
	return Promise.all(waits);
}

async function navigate(handlers, path, mode = 'navigate') {
	const event = { request: new FakeRequest(path, { mode }), waitUntil() {}, respondWith(p) { this.promise = p; } };
	handlers.fetch(event);
	return event.promise;
}

async function oldCopy(storage) {
	const old = await storage.open(OLD);
	await old.put('/', response(200, 'text/html', { body: '<script src="/pkg/000000000001/aac_web.js"></script>' }));
	await old.put('/pkg/000000000001/aac_web.js', response(200, 'text/javascript'));
	await old.put('/pkg/000000000001/aac_web_bg.wasm', response(200, 'application/wasm'));
	await old.put('/app/accounts', response(200, 'text/html'));
	return old;
}

test('installing downloads the whole app into the new cache, each address fresh from the server', async () => {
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
	for (const page of PAGE_ADDRESSES) assert.ok(asked.some(([address]) => address === page), `${page} is precached`);
	const mine = storage.named.get(NEW);
	for (const address of PRECACHE) assert.ok(await mine.match(address), `${address} is in the new copy`);
});

const packaged = new URL('../../dist/ui/', import.meta.url);
const SCENES = 'aac-shell-scenes';
const MIME = { html: 'text/html; charset=utf-8', js: 'text/javascript', mjs: 'text/javascript', mp3: 'audio/mpeg' };
const MB = 1e6;
const hash = (bytes) => createHash('sha256').update(bytes).digest('hex').slice(0, 12);
const isScene = (address) => /^\/pkg\/[a-f0-9]{12}\/[^/]+\.(mjs|mp3)$/.test(address);
const offline = async () => { throw new Error('offline'); };

function packagedRelease() {
	const read = (path) => fs.readFileSync(new URL(path, packaged));
	const page = read('app/index.html').toString();
	const list = JSON.parse(/var PRECACHE = (\[[^;]*\]);/.exec(read('sw.js').toString())[1]);
	const scenes = new Map(page.split(/['"]/).filter(isScene).map((address) => [address, read(address.slice(1))]));
	assert.equal(scenes.size, 22, 'five modules and seventeen recordings');
	for (const [address, bytes] of scenes) assert.ok(address.startsWith(`/pkg/${hash(bytes)}/`), address);
	const assets = list.filter((address) => !PAGE_ADDRESSES.includes(address) && !isScene(address));
	const files = new Map(assets.map((address) => [address, read(address.split('?')[0].slice(1))]));
	return { id: NEW_ID, page, pageId: identity(page), list, files, scenes };
}

const identity = (page) => /data-aac-page="([a-f0-9]{12})"/.exec(page)[1];

function laterRelease(release, id, ...changed) {
	let page = release.page.replace(`data-aac-page="${release.pageId}"`, `data-aac-page="${id}"`);
	let list = release.list;
	const scenes = new Map();
	for (const [address, bytes] of release.scenes) {
		const name = address.split('/').at(-1);
		const next = changed.includes(name) ? Buffer.concat([bytes, Buffer.from(id)]) : bytes;
		const moved = `/pkg/${hash(next)}/${name}`;
		scenes.set(moved, next);
		page = page.replaceAll(address, moved);
		list = list.map((entry) => (entry === address ? moved : entry));
	}
	return { ...release, id, page, pageId: id, list, scenes };
}

const named = (release, name) => [...release.scenes.keys()].find((address) => address.endsWith('/' + name));

function serve(release, asked = [], fault = () => undefined) {
	return async (address, request) => {
		asked.push(address);
		const path = address.split('?')[0];
		const page = PAGE_ADDRESSES.includes(path);
		const body = page ? release.page : release.files.get(address) ?? release.scenes.get(path);
		const type = page ? MIME.html : MIME[path.split('.').at(-1)] ?? 'application/octet-stream';
		return await fault(path, body, request) ?? (body === undefined ? response(404, 'text/plain') : response(200, type, { body }));
	};
}

const run = (release, storage, fetch = serve(release), windows = undefined) =>
	loadWorker(fetch, storage, release.list, release.id, release.pageId, windows);

async function takeOver(release, storage, fetch, windows = ['the only tab'], reloading = windows.at(-1)) {
	const worker = run(release, storage, fetch, windows);
	await lifecycle(worker.handlers, 'install');
	await message(worker.handlers, { type: 'activate-now' }, { source: { id: reloading } });
	await lifecycle(worker.handlers, 'activate');
	return worker;
}

const read = async (worker, address) => Buffer.from(await (await navigate(worker.handlers, address, 'cors')).arrayBuffer());

async function openAll(worker, release) {
	for (const [address, bytes] of release.scenes) assert.ok((await read(worker, address)).equals(bytes), address);
}

const storedPaths = (storage) => [...storage.named.get(SCENES)?.store.keys() ?? []].map((url) => new URL(url).pathname).sort();
const stored = async (storage) => storedPaths(storage).filter(isScene);
const release = packagedRelease();

test('a scene file that is missing, silent, wrong or unreachable never holds up an install', async () => {
	for (const name of ['scenery.mjs', 'field-heat.mp3']) {
		const broken = named(release, name);
		for (const [label, answer] of [
			['missing', () => response(404, 'text/plain')],
			['silent', () => new Promise(() => {})],
			['wrong', (body) => response(200, MIME[name.split('.')[1]], { body: Buffer.concat([body, Buffer.from('x')]) })],
			['unreachable', offline],
		]) {
			const storage = fakeCaches();
			await oldCopy(storage);
			const reached = Promise.withResolvers();
			const worker = run(release, storage, serve(release, [], (path, body) => {
				if (path !== broken) return undefined;
				setImmediate(() => reached.resolve(`waits for ${path}`));
				return answer(body);
			}));
			const outcome = await Promise.race([
				lifecycle(worker.handlers, 'install').then(() => 'installed', (error) => error.message),
				reached.promise,
			]);
			assert.equal(outcome, 'installed', `${label} ${name}`);
			await lifecycle(worker.handlers, 'activate');
			assert.deepEqual(await storage.keys(), [NEW], `${label} ${name}: the new copy takes over`);
		}
	}
});

test('a visitor who never opens the hologram downloads and stores nothing of it, at the first visit and at an update', async () => {
	const storage = fakeCaches();
	const later = laterRelease(release, '00000000000b', 'hologram.mjs');
	for (const each of [release, later]) {
		const asked = [];
		const worker = await takeOver(each, storage, serve(each, asked));
		for (const page of PAGE_ADDRESSES) assert.equal((await navigate(worker.handlers, page)).status, 200, page);
		assert.deepEqual(asked.filter((address) => isScene(address)), [], each.id);
		assert.deepEqual(await storage.keys(), [`aac-shell-${each.id}`]);
		assert.ok(storage.used() < 10 * MB, `${storage.used()} bytes stored`);
	}
});

test('an opened scene works offline, and a later release downloads only the files it changed', async () => {
	const storage = fakeCaches();
	await openAll(await takeOver(release, storage), release);
	const online = [...storage.named.get(NEW).store.keys()].map((url) => url.slice(ORIGIN.length)).sort();
	assert.deepEqual(online, release.list.toSorted(), 'the saved app itself holds no scene file');
	await openAll(run(release, storage, offline), release);

	const same = laterRelease(release, '00000000000b');
	const asked = [];
	await takeOver(same, storage, serve(same, asked));
	assert.deepEqual(asked.filter(isScene), [], 'nothing changed, nothing is downloaded');
	await openAll(run(same, storage, offline), same);

	const changed = laterRelease(same, '00000000000c', 'hologram.mjs', 'score-heat.mp3');
	const wanted = ['hologram.mjs', 'score-heat.mp3'].map((name) => named(changed, name)).sort();
	asked.length = 0;
	const worker = await takeOver(changed, storage, serve(changed, asked));
	assert.deepEqual(asked.filter(isScene), [], 'an update waits for the next opening');
	await openAll(worker, changed);
	assert.deepEqual(asked.filter(isScene).sort(), wanted);
	await openAll(run(changed, storage, offline), changed);
	assert.deepEqual(await stored(storage), [...changed.scenes.keys()].sort(), 'files no release names are gone');
});

async function startPage(worker, path = '/app/home') {
	const waits = [];
	const event = { request: new FakeRequest(path, { mode: 'navigate' }), waitUntil: (p) => waits.push(p), respondWith(p) { this.promise = p; } };
	worker.handlers.fetch(event);
	const page = await event.promise;
	await Promise.all(waits);
	return page;
}

test('a tab keeps the scene files of its release through every later update, and they go once it is closed', async () => {
	const storage = fakeCaches();
	const tabs = ['the tab that stays', 'the tab that updates'];
	const own = named(release, 'hologram.mjs');
	await openAll(await takeOver(release, storage, undefined, tabs), release);
	let latest = release;
	for (const id of ['00000000000b', '00000000000c', '00000000000d', '00000000000e']) {
		const later = laterRelease(latest, id, 'hologram.mjs', 'score-heat.mp3');
		const replaced = named(latest, 'hologram.mjs');
		const worker = await takeOver(later, storage, undefined, tabs);
		assert.ok((await read(run(later, storage, offline, tabs), own + '?retry=2')).equals(release.scenes.get(own)), `${id}: offline`);
		tabs[1] = `the tab that runs ${id}`;
		await openAll(worker, later);
		await startPage(worker);
		assert.equal((await stored(storage)).length, 22 + 2, `${id}: one changed file and one changed song beside the ${id} set`);
		assert.equal((await stored(storage)).includes(replaced), replaced === own, `${id}: no tab runs the replaced release any more`);
		latest = later;
	}
	const last = run(latest, storage, offline, tabs);
	tabs.shift();
	await startPage(last);
	assert.deepEqual(storedPaths(storage), [...latest.scenes.keys()].sort(), 'nothing of a closed tab is left');
	await openAll(last, latest);
});

test('the tab that reloads into the update needs nothing older, and the last tab that did not ask for it does', async () => {
	const [b, c] = ['00000000000b', '00000000000c'].map((id) => laterRelease(release, id, 'hologram.mjs'));
	for (const [reloading, kept] of [['first', []], ['closed by now', [named(release, 'hologram.mjs')]]]) {
		const storage = fakeCaches();
		const tabs = ['first', 'second'];
		await openAll(await takeOver(release, storage, undefined, tabs), release);
		await openAll(await takeOver(b, storage, undefined, tabs), b);
		await takeOver(c, storage, undefined, ['first'], reloading);
		assert.deepEqual((await stored(storage)).filter((path) => !c.scenes.has(path)), kept, reloading);
	}
});

test('two open tabs without a stored scene get no store from an update', async () => {
	const storage = fakeCaches();
	const tabs = ['first', 'second'];
	await takeOver(release, storage, undefined, tabs);
	await takeOver(laterRelease(release, '00000000000b', 'hologram.mjs'), storage, undefined, tabs);
	assert.deepEqual(await storage.keys(), ['aac-shell-00000000000b']);
});

test('a saved page that cannot be read costs no scene file', async () => {
	const storage = fakeCaches();
	await openAll(await takeOver(release, storage), release);
	storage.named.get(SCENES).store.set(`${ORIGIN}/window/closed`, response(200, 'text/plain'));
	storage.named.get(NEW).store.delete(`${ORIGIN}/`);
	await startPage(run(release, storage, offline));
	assert.deepEqual(await stored(storage), [...release.scenes.keys()].sort());
});

test('a stored scene file plays only while its bytes match its address, and only the right bytes replace it', async () => {
	for (const name of ['landscapes.mjs', 'field-ribbon.mp3']) {
		const address = named(release, name);
		const bytes = release.scenes.get(address);
		const type = MIME[name.split('.')[1]];
		const swapped = Buffer.from(bytes);
		swapped[swapped.length - 1] ^= 1;
		for (const damaged of [
			response(200, type, { body: bytes.subarray(0, -1) }),
			response(200, type, { body: swapped }),
			response(200, 'text/html', { body: bytes }),
			response(200, type, { body: bytes, redirected: true }),
		]) {
			const storage = fakeCaches();
			await takeOver(release, storage);
			const store = await storage.open(SCENES);
			await store.put(address, damaged);
			await assert.rejects(read(run(release, storage, offline), address), /offline/);
			const wrong = [];
			const lying = run(release, storage, serve(release, wrong, () => response(200, type, { body: swapped })));
			await assert.rejects(read(lying, address), /another file/, 'bytes that are not this file never reach the page');
			assert.deepEqual(wrong, [address, address], 'a wrong answer is asked for once more, past the browser cache');
			assert.equal(await store.match(address), damaged, 'and never stored');
			assert.ok((await read(run(release, storage), address)).equals(bytes));
			assert.ok((await read(run(release, storage, offline), address)).equals(bytes), 'repaired');
		}
	}
});

test('the right file plays even when it may not be stored, and a refusal reaches the page as it is', async () => {
	const address = named(release, 'landscapes.mjs');
	const storage = fakeCaches();
	const asked = [];
	const kept = run(release, storage, serve(release, asked, (path, body) => {
		const answer = response(200, MIME.mjs, { body });
		answer.headers.set('cache-control', 'no-store');
		return answer;
	}));
	assert.ok((await read(kept, address)).equals(release.scenes.get(address)));
	assert.deepEqual(asked, [address], 'one download is enough');
	assert.deepEqual(await stored(storage), []);
	const gone = run(release, storage, serve(release, [], () => response(404, 'text/plain')));
	assert.equal((await navigate(gone.handlers, address, 'cors')).status, 404);
});

test('one download from the browser cache is enough, and a damaged one is fetched past it', async () => {
	const address = named(release, 'landscapes.mjs');
	const bytes = release.scenes.get(address);
	const modes = [];
	const cached = (body) => async (path, request) => {
		modes.push(request.cache);
		return response(200, MIME.mjs, { body: request.cache === 'reload' ? bytes : body });
	};
	for (const [body, expected] of [[bytes, ['default']], [bytes.subarray(1), ['default', 'reload']]]) {
		const storage = fakeCaches();
		modes.length = 0;
		assert.ok((await read(run(release, storage, cached(body)), address)).equals(bytes));
		assert.deepEqual(modes, expected);
		assert.deepEqual(await stored(storage), [address]);
	}
});

test('a retry reads the one stored file, and a no-store request is left to the network', async () => {
	const address = named(release, 'landscapes.mjs');
	const storage = fakeCaches();
	const worker = await takeOver(release, storage);
	for (const suffix of ['', '?retry=2', '?retry=3']) {
		assert.ok((await read(worker, address + suffix)).equals(release.scenes.get(address)));
		worker.handlers = run(release, storage, offline).handlers;
	}
	assert.deepEqual([...storage.named.get(SCENES).store.keys()], [ORIGIN + address]);
	let answered = false;
	worker.handlers.fetch({ request: new FakeRequest(address, { cache: 'no-store' }), waitUntil() {}, respondWith() { answered = true; } });
	assert.equal(answered, false);
});

test('a full or broken store still plays the scene from the network', async () => {
	const address = named(release, 'scenery.mjs');
	for (const fault of ['full', 'closed']) {
		const storage = fakeCaches(fault === 'full' ? 12 * MB : Infinity);
		const worker = await takeOver(release, storage);
		const open = storage.open;
		if (fault === 'closed') storage.open = async (name) => (name === SCENES ? offline() : open(name));
		assert.ok((await read(worker, address)).equals(release.scenes.get(address)), fault);
		assert.deepEqual(await stored(storage), []);
		assert.equal((await navigate(run(release, storage, offline).handlers, '/')).status, 200);
	}
});

test('an update that lacks room takes it from the scene files, and only then', async () => {
	const later = laterRelease(release, '00000000000b');
	for (const [limit, opened, kept] of [[40 * MB, false, 0], [40 * MB, true, 0], [200 * MB, true, 22]]) {
		const storage = fakeCaches(limit);
		const worker = await takeOver(release, storage);
		if (opened) await openAll(worker, release);
		await takeOver(later, storage);
		assert.deepEqual((await storage.keys()).filter((name) => name !== SCENES), ['aac-shell-00000000000b']);
		assert.equal((await stored(storage)).length, kept, `${limit / MB} MB, opened: ${opened}`);
		assert.equal((await navigate(run(later, storage, offline).handlers, '/')).status, 200);
	}
	const storage = fakeCaches(12 * MB);
	await takeOver(release, storage);
	await assert.rejects(lifecycle(run(later, storage).handlers, 'install'), { name: 'QuotaExceededError' });
	assert.deepEqual(await storage.keys(), [NEW], 'without scene files to give up, the installed copy stays');
});

test('a lost connection during an update costs no stored scene file', async () => {
	const storage = fakeCaches();
	await openAll(await takeOver(release, storage), release);
	const later = laterRelease(release, '00000000000b');
	const broken = run(later, storage, serve(later, [], (path) => (path === '/bridge.js' ? offline() : undefined)));
	await assert.rejects(lifecycle(broken.handlers, 'install'), /offline/);
	assert.deepEqual((await storage.keys()).sort(), [NEW, SCENES]);
	await openAll(run(release, storage, offline), release);
});

test('Reload lets go of a scene file that never answers, so the waiting update can take over', async () => {
	const silent = named(release, 'scenery.mjs');
	const asked = Promise.withResolvers();
	let mute = false;
	const worker = await takeOver(release, fakeCaches(), serve(release, [], (path, body, { signal }) => {
		if (!mute || path !== silent) return undefined;
		asked.resolve('asked');
		return new Promise((resolve, reject) => signal?.addEventListener('abort', () => reject(signal.reason)));
	}));
	mute = true;
	const opening = read(worker, silent).then(() => 'opened', (error) => error.name);
	assert.equal(await Promise.race([asked.promise, opening]), 'asked');
	await message(worker.handlers, { type: 'activate' });
	await message(worker.handlers, { type: 'activate-now' });
	assert.equal(await Promise.race([opening, new Promise((resolve) => setImmediate(resolve, 'still waiting'))]), 'AbortError');
	const other = named(release, 'landscapes.mjs');
	assert.ok((await read(worker, other)).equals(release.scenes.get(other)), 'the worker still opens scenes afterwards');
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
	const { handlers, claimed } = loadWorker(async (address) => served(address), storage);
	await lifecycle(handlers, 'install');
	await lifecycle(handlers, 'activate');
	assert.deepEqual([...storage.named.keys()], [NEW], 'the older copy goes once the new one is whole');
	assert.equal(claimed.count, 1);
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
	const storage = fakeCaches();
	const old = await oldCopy(storage);
	await old.put('/bridge.js', response(200, 'text/html; charset=utf-8', { body: '<!doctype html>' }));
	await old.put('/transport.mjs', response(200, 'text/html', { body: '<!doctype html>' }));
	await old.put('/pkg/000000000001/aac_web.js', response(200, 'text/javascript'));
	const { handlers } = loadWorker(async (address) => served(address), storage);
	await lifecycle(handlers, 'install');
	storage.named.get(NEW).store.delete(`${ORIGIN}/pkg/0123456789ab/aac_web_bg.wasm`);
	await lifecycle(handlers, 'activate');
	assert.ok(storage.named.has(OLD), 'the older copy stays while the new one is incomplete');
	assert.equal(await old.match('/bridge.js'), undefined, 'the page under /bridge.js is gone');
	assert.equal(await old.match('/transport.mjs'), undefined, 'the page under a module is gone');
	assert.ok(await old.match('/pkg/000000000001/aac_web.js'), 'a real module is kept');
});

test('the module sweep reads the HTML kind in any letter case and stays inside the shell caches', async () => {
	const storage = fakeCaches();
	const old = await oldCopy(storage);
	await old.put('/bridge.js', response(200, 'Text/HTML; charset=utf-8', { body: '<!doctype html>' }));
	await old.put('/transport.mjs', response(200, 'text/javascript', { body: 'export const frame = 0;' }));
	const foreign = await storage.open('some-other-app-cache');
	await foreign.put('/bridge.js', response(200, 'text/html', { body: '<!doctype html>' }));
	const { handlers } = loadWorker(async (address) => served(address), storage);
	await lifecycle(handlers, 'install');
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



async function message(handlers, data, { ports = [], source = { id: 'the only tab' } } = {}) {
	const waits = [];
	handlers.message({ data, ports, source, waitUntil: (p) => waits.push(p) });
	return Promise.all(waits);
}

async function renew(worker) {
	const answers = [];
	await message(worker.handlers, { type: 'renew-copy' }, { ports: [{ postMessage: (answer) => answers.push(answer) }] });
	return answers;
}

async function damagedCopy(storage) {
	await openAll(await takeOver(release, storage), release);
	const saved = storage.named.get(NEW);
	for (const url of saved.store.keys()) if (url.endsWith('/aac_web_bg.wasm')) saved.store.set(url, response(200, 'application/wasm', { body: 'cut short' }));
	return saved.store;
}

const copyOf = (store) => Object.fromEntries([...store].map(([url, file]) => [url.slice(ORIGIN.length), file]));
const wholeCopy = async (store) => {
	for (const [address, file] of Object.entries(copyOf(store))) {
		const right = PAGE_ADDRESSES.includes(address) ? Buffer.from(release.page) : release.files.get(address);
		if (!Buffer.from(await file.arrayBuffer()).equals(right)) return false;
	}
	return store.size === release.list.length;
};

test('a page that cannot start has the worker fetch its whole copy again, in place and past every cache', async () => {
	const storage = fakeCaches();
	const store = await damagedCopy(storage);
	assert.equal(await wholeCopy(store), false);
	const modes = new Set(), asked = [];
	const worker = run(release, storage, serve(release, asked, (path, body, { cache }) => void modes.add(cache)));
	assert.deepEqual(await renew(worker), [true]);
	assert.deepEqual(asked.sort(), release.list.toSorted());
	assert.deepEqual([...modes], ['reload']);
	assert.equal(await wholeCopy(store), true);
	assert.deepEqual(await storage.keys(), [NEW, SCENES]);
	await openAll(run(release, storage, offline), release);
});

test('a copy that cannot be fetched whole and right leaves the saved one as it was', async () => {
	const page = (body) => (path) => (PAGE_ADDRESSES.includes(path) ? response(200, MIME.html, { body }) : undefined);
	const torn = () => ({ ...response(200, 'application/octet-stream'), arrayBuffer: offline, clone() { return this; } });
	for (const [label, fault] of [
		['no connection', offline],
		['a page that is not the dashboard for everything', () => response(200, MIME.html, { body: 'Please sign in to the network' })],
		['that page for the pages alone', page('Please sign in to the network')],
		['the page of another release', page(laterRelease(release, '00000000000b').page)],
		['one missing file', (path) => (path === '/bridge.js' ? response(404, 'text/plain') : undefined)],
		['one download that breaks off', (path) => (path === '/computers.json' ? torn() : undefined)],
	]) {
		const storage = fakeCaches();
		const store = await damagedCopy(storage);
		const before = copyOf(store);
		assert.deepEqual(await renew(run(release, storage, serve(release, [], fault))), [false], label);
		assert.deepEqual(copyOf(store), before, label);
		assert.deepEqual(await storage.keys(), [NEW, SCENES], label);
	}
});

test('pages that ask at the same time share one download, and a later one gets its own', async () => {
	const storage = fakeCaches();
	await damagedCopy(storage);
	const asked = [];
	const worker = run(release, storage, serve(release, asked));
	assert.deepEqual(await Promise.all([renew(worker), renew(worker)]), [[true], [true]]);
	assert.equal(asked.length, release.list.length);
	await renew(worker);
	assert.equal(asked.length, 2 * release.list.length);
});

test('after a renewal that failed the server answers first, and the saved copy stands in without it', async () => {
	const storage = fakeCaches();
	const store = await damagedCopy(storage);
	const damaged = copyOf(store);
	const program = release.list.find((address) => address.endsWith('/aac_web_bg.wasm'));
	const lines = {
		'a sign-in page': async () => response(200, MIME.html, { body: 'Sign in to this network' }),
		'the program is missing': serve(release, [], (path) => (path === program ? response(404, 'text/plain') : undefined)),
		down: offline,
		up: serve(release),
	};
	let line = 'a sign-in page';
	const worker = run(release, storage, (path, request) => lines[line](path, request));
	const text = async (path) => (await navigate(worker.handlers, path)).text();
	assert.equal(identity(await text('/app/home')), release.pageId, 'an installed copy answers without the server');
	assert.deepEqual(await renew(worker), [false]);
	assert.equal(await text('/app/home'), 'Sign in to this network', 'the visitor sees what the network wants');
	for (line of ['the program is missing', 'down']) {
		await startPage(worker);
		assert.equal(identity(await text('/app/home')), release.pageId, line);
		assert.equal((await read(worker, program)).toString(), 'cut short', `${line}: the copy stands in as it is`);
		assert.deepEqual(copyOf(store), damaged, line);
	}
	line = 'up';
	assert.ok((await read(worker, program)).equals(release.files.get(program)), 'the server gives the right program');
	await startPage(worker);
	assert.equal(await wholeCopy(store), true, 'the next start saved the whole copy');
	line = 'down';
	assert.ok((await read(worker, program)).equals(release.files.get(program)));
});

test('a copy that had lost a part answers again as soon as it is whole', async () => {
	const storage = fakeCaches();
	await oldCopy(storage);
	const worker = loadWorker(async (address) => served(address), storage);
	await lifecycle(worker.handlers, 'install');
	storage.named.get(NEW).store.delete(`${ORIGIN}/pkg/0123456789ab/aac_web_bg.wasm`);
	assert.match(await (await navigate(worker.handlers, '/')).text(), /000000000001/, 'the older copy stands in');
	assert.deepEqual(await renew(worker), [true]);
	assert.match(await (await navigate(worker.handlers, '/')).text(), /0123456789ab/);
});

test('an update that installs meanwhile keeps its copy, and its takeover ends the renewal', async () => {
	const storage = fakeCaches();
	const store = await damagedCopy(storage);
	const later = laterRelease(release, '00000000000b', 'hologram.mjs');
	const halfway = Promise.withResolvers(), online = Promise.withResolvers();
	const update = run(later, storage, serve(later, [], async (path) => {
		if (path === '/bridge.js') { halfway.resolve(); await online.promise; }
	}));
	const installed = lifecycle(update.handlers, 'install');
	await halfway.promise;
	assert.deepEqual(await renew(run(release, storage)), [true]);
	assert.equal(await wholeCopy(store), true);
	online.resolve();
	await installed;
	assert.deepEqual(await storage.keys(), [NEW, SCENES, 'aac-shell-00000000000b']);

	const whole = copyOf(store);
	const underWay = Promise.withResolvers();
	const silent = run(release, storage, serve(release, [], (path, body, { signal }) => new Promise((resolve, reject) => {
		signal.addEventListener('abort', () => reject(signal.reason));
		underWay.resolve();
	})));
	const renewal = renew(silent);
	await underWay.promise;
	await message(silent.handlers, { type: 'activate-now' });
	assert.deepEqual(await renewal, [false]);
	assert.deepEqual(copyOf(store), whole);
	await lifecycle(update.handlers, 'activate');
	assert.deepEqual((await storage.keys()).sort(), ['aac-shell-00000000000b', SCENES]);
	assert.equal((await navigate(run(later, storage, offline).handlers, '/')).status, 200);
});

test('a renewal that lacks room takes it from the scene files', async () => {
	const storage = fakeCaches();
	await damagedCopy(storage);
	const full = fakeCaches(storage.used());
	for (const [name, { store }] of storage.named) {
		const cache = await full.open(name);
		for (const [url, file] of store) await cache.put(url, file);
	}
	assert.deepEqual(await renew(run(release, full)), [true]);
	assert.equal(await wholeCopy(full.named.get(NEW).store), true);
	assert.deepEqual(await stored(full), []);
});

test('an update takes over only when every page is its own', async () => {
	const later = laterRelease(release, '00000000000b', 'hologram.mjs');
	const stale = (...pages) => serve(later, [], (path) => (pages.includes(path) ? response(200, MIME.html, { body: release.page }) : undefined));
	for (const pages of [['/app/home'], ['/'], PAGE_ADDRESSES]) {
		const storage = fakeCaches();
		await openAll(await takeOver(release, storage), release);
		await assert.rejects(lifecycle(run(later, storage, stale(...pages)).handlers, 'install'), /holds another release's page: \//, pages.join());
		assert.deepEqual(await storage.keys(), [NEW, SCENES]);
		await openAll(run(release, storage, offline), release);
	}
	const storage = fakeCaches();
	await openAll(await takeOver(release, storage), release);
	await takeOver(later, storage, stale());
	for (const page of PAGE_ADDRESSES) assert.equal(identity(await (await navigate(run(later, storage, offline).handlers, page)).text()), later.id, page);
});

test('Reload: a waiting worker with its whole copy takes over when the page asks, and only then drops the old copy', async () => {
	const storage = fakeCaches();
	await oldCopy(storage);
	const { handlers, claimed, skipped } = loadWorker(async (address) => served(address), storage);
	await lifecycle(handlers, 'install');
	assert.equal(skipped.count, 0, 'an install alone waits for the next launch');
	assert.ok(storage.named.has(OLD), 'the installed copy stays while the new one waits');
	await message(handlers, { type: 'activate-now' });
	assert.equal(skipped.count, 1, 'the page asked: the waiting worker activates now');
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
