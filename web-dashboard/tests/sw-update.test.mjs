import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import vm from 'node:vm';
import { runtimeSource, workerGlobals } from './fixtures/sw-runtime.mjs';

const PAGE_ADDRESSES = ['/', '/app/home', '/app/analytics', '/app/accounts', '/app/status', '/app/scoreboard'];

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
	return { status, type: 'basic', redirected, headers, text: async () => body, arrayBuffer: async () => Uint8Array.from(body).buffer, clone() { return this; } };
}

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

test('a hologram update requires matching modules even when the runtime and stylesheet did not change', async () => {
	const renderer = '/pkg/aaaaaaaabbbb/hologram.mjs';
	const detector = '/pkg/ccccccccdddd/detector.mjs';
	const precache = [...PRECACHE, renderer, detector];
	for (const fault of ['changed', 'interrupted', null]) {
		const storage = fakeCaches();
		await oldCopy(storage);
		const worker = loadWorker(async address => {
			if (fault === 'interrupted' && address === detector) throw new Error('download failed');
			if (!PAGE_ADDRESSES.includes(address)) return served(address);
			const model = fault === 'changed' && address === '/' ? detector.replace('dddd', 'aaaa') : detector;
			const body = await served(address).text() + JSON.stringify([renderer, model]);
			return response(200, 'text/html', { body });
		}, storage, precache);
		if (fault) {
			await assert.rejects(lifecycle(worker.handlers, 'install'));
			assert.equal(storage.named.has(NEW), false);
		} else {
			await lifecycle(worker.handlers, 'install');
			const cache = storage.named.get(NEW);
			assert.ok(await cache.match(renderer));
			assert.ok(await cache.match(detector));
			const retry = loadWorker(async () => { throw new Error('offline'); }, storage, precache);
			for (const module of [renderer, detector]) {
				assert.equal((await navigate(retry.handlers, module + '?retry=2')).status, 200);
				await assert.rejects(navigate(retry.handlers, module + '?other=2'));
			}
			cache.store.delete(absolute(detector));
			await lifecycle(worker.handlers, 'activate');
			const offline = loadWorker(async () => { throw new Error('offline'); }, storage, precache);
			assert.match(await (await navigate(offline.handlers, '/')).text(), /000000000001/);
		}
		assert.ok(storage.named.has(OLD));
	}
});

const moduleNames = ['hologram.mjs', 'detector.mjs', 'landscapes.mjs', 'scenery.mjs', 'acoustics.mjs'];
const splitLoaders = 'aacLoadHologram aacLoadDetector aacLoadLandscapes aacLoadScenery aacLoadAcoustics';

function hologramRelease(storage, id, modules, loaders = modules.size === 2 ? 'aacLoadHologram' : splitLoaders) {
	const precache = [...PRECACHE, ...modules.keys()];
	const worker = fetch => loadWorker(fetch, storage, precache, id);
	const install = async () => {
		const active = worker(async path => {
			if (modules.has(path)) return response(200, path.endsWith('.mp3') ? 'audio/mpeg' : 'text/javascript', { body: modules.get(path) });
			if (!PAGE_ADDRESSES.includes(path)) return served(path);
			const body = await served(path).text() + loaders + JSON.stringify([...modules.keys()]);
			return response(200, 'text/html', { body });
		});
		await lifecycle(active.handlers, 'install');
		return active;
	};
	return { install, worker, name: 'aac-shell-' + id };
}

const hash = source => createHash('sha256').update(source).digest('hex').slice(0, 12);

function packagedModules(tag) {
	const ui = new URL('../../dist/ui/', import.meta.url);
	const html = fs.readFileSync(new URL('app/index.html', ui), 'utf8');
	for (const loader of splitLoaders.split(' ')) assert.ok(html.includes(loader), loader);
	return new Map(moduleNames.map(name => {
		const path = html.split(/['"]/).find(path => path.endsWith('/' + name) && path.startsWith('/pkg/'));
		const source = fs.readFileSync(new URL(path.slice(1), ui), 'utf8');
		assert.equal(path, `/pkg/${hash(source)}/${name}`);
		const body = tag ? source + `\nexport const fixtureRelease = "${tag}";\n` : source;
		return [`/pkg/${hash(body)}/${name}`, body];
	}));
}

function withRecordings() {
	const ui = new URL('../../dist/ui/', import.meta.url);
	const html = fs.readFileSync(new URL('app/index.html', ui), 'utf8');
	const modules = packagedModules();
	const paths = html.split(/['"]/).filter(p => p.startsWith('/pkg/') && p.endsWith('.mp3'));
	assert.equal(paths.length, 17);
	for (const path of paths) {
		const bytes = fs.readFileSync(new URL(path.slice(1), ui));
		assert.ok(path.startsWith('/pkg/' + hash(bytes) + '/'));
		modules.set(path, bytes);
	}
	return modules;
}

const recordedLoaders = splitLoaders + ' aac-landscape-recordings';

test('a short or substituted song with successful status cannot evict the previous offline app', async () => {
	const modules = withRecordings();
	const path = [...modules.keys()].find(p => p.endsWith('/score-heat.mp3'));
	const song = modules.get(path);
	const switched = Buffer.from(song);
	switched[switched.length - 1] ^= 1;
	for (const bad of [song.subarray(0, -1024), switched]) {
		const storage = fakeCaches();
		const old = await oldCopy(storage);
		const release = hologramRelease(storage, NEW_ID, new Map(modules).set(path, bad), recordedLoaders);
		await assert.rejects(release.install(), { message: 'The new app copy is incomplete: ' + path + '.' });
		assert.deepEqual(await storage.keys(), [OLD]);
		assert.ok(await old.match('/'));
	}
});

test('a missing recording is restored at its verified canonical address on play or retry, including after worker restart', async () => {
	const modules = withRecordings();
	const path = [...modules.keys()].find(p => p.endsWith('/score-heat.mp3'));
	const song = modules.get(path);
	const substituted = Buffer.from(song);
	substituted[substituted.length - 1] ^= 1;
	const offline = async () => { throw new Error('offline'); };
	for (const [suffix, restarted] of [['', false], ['?retry=2', true]]) {
		const storage = fakeCaches();
		const release = hologramRelease(storage, NEW_ID, modules, recordedLoaders);
		await lifecycle((await release.install()).handlers, 'activate');
		const cache = await storage.open(release.name);
		const reads = [];
		let body = substituted;
		const { handlers } = release.worker(async (key, request) => {
			if (key !== path) return offline();
			reads.push([key, request.cache]);
			return response(200, 'audio/mpeg', { body });
		});
		if (!restarted) assert.equal((await navigate(handlers, path, 'cors')).status, 200);
		assert.equal(await cache.delete(path), true);
		if (restarted) assert.equal((await navigate(handlers, '/')).status, 503);
		await assert.rejects(navigate(handlers, path + '?retry=2&extra=1', 'cors'), /offline/);
		await assert.rejects(navigate(handlers, path + suffix, 'cors'), /incomplete/);
		assert.equal(await cache.match(path), undefined);
		body = song;
		const result = await navigate(handlers, path + suffix, 'cors');
		assert.deepEqual(Buffer.from(await result.arrayBuffer()), song);
		assert.deepEqual(reads, [[path, 'reload'], [path, 'reload']]);
		assert.equal(await cache.match(path + '?retry=2'), undefined);
		assert.deepEqual(Buffer.from(await (await cache.match(path)).arrayBuffer()), song);
		for (const worker of [handlers, release.worker(offline).handlers]) {
			assert.equal((await navigate(worker, '/')).status, 200);
			const cached = await navigate(worker, path, 'cors');
			assert.deepEqual(Buffer.from(await cached.arrayBuffer()), song);
		}
		assert.equal(reads.length, 2);
	}
});

test('recording repairs never write a new song into the fallback copy or cache unknown songs', async () => {
	const modules = withRecordings();
	const path = [...modules.keys()].find(p => p.endsWith('/score-heat.mp3'));
	const song = modules.get(path);
	const storage = fakeCaches();
	const old = await oldCopy(storage);
	const release = hologramRelease(storage, NEW_ID, modules, recordedLoaders);
	await release.install();
	const cache = await storage.open(release.name);
	await cache.delete(path);
	const { handlers } = release.worker(async key => {
		if (!key.endsWith('.mp3')) throw new Error('offline');
		return response(200, 'audio/mpeg', { body: song });
	});
	const home = async () => (await navigate(handlers, '/')).text();
	assert.match(await home(), /000000000001/);
	const reply = await navigate(handlers, path + '?retry=6', 'cors');
	assert.deepEqual(Buffer.from(await reply.arrayBuffer()), song);
	assert.ok(await cache.match(path));
	assert.equal(await old.match(path), undefined);
	assert.match(await home(), /000000000001/);
	const other = path.replace('score-heat', 'field-ring');
	assert.ok(!modules.has(other));
	await navigate(handlers, other, 'cors');
	assert.equal(await storage.match(other), undefined);
});

test('overlapping repairs clear a fresh offline miss between the song and environment downloads', async () => {
	const modules = withRecordings();
	const paths = [...modules.keys()].filter(p => /\/(field|score)-heat\.mp3$/.test(p));
	assert.equal(paths.length, 2);
	const storage = fakeCaches();
	const release = hologramRelease(storage, NEW_ID, modules, recordedLoaders);
	await lifecycle((await release.install()).handlers, 'activate');
	const cache = await storage.open(release.name);
	for (const path of paths) assert.ok(await cache.delete(path));
	const started = Promise.withResolvers();
	const held = Promise.withResolvers();
	const { handlers } = release.worker(async key => {
		if (!paths.includes(key)) throw new Error('offline');
		if (key === paths[0]) {
			started.resolve();
			await held.promise;
		}
		return response(200, 'audio/mpeg', { body: modules.get(key) });
	});
	const launch = async () => (await navigate(handlers, '/')).status;
	const first = navigate(handlers, paths[0], 'cors');
	await started.promise;
	assert.equal(await launch(), 503);
	assert.equal((await navigate(handlers, paths[1], 'cors')).status, 200);
	assert.equal(await launch(), 503);
	held.resolve();
	assert.equal((await first).status, 200);
	assert.equal(await launch(), 200);
});

test('a matching prior recording can refill the installed copy offline without changing the active shell', async () => {
	const modules = withRecordings();
	const path = [...modules.keys()].find(p => p.endsWith('/score-heat.mp3'));
	const storage = fakeCaches();
	const previous = hologramRelease(storage, '000000000001', modules, recordedLoaders);
	await lifecycle((await previous.install()).handlers, 'activate');
	const release = hologramRelease(storage, NEW_ID, modules, recordedLoaders);
	await release.install();
	const owner = await storage.open(release.name);
	assert.equal(await owner.delete(path), true);
	const { handlers } = release.worker(async () => { throw new Error('offline'); });
	const recovered = await navigate(handlers, path, 'cors');
	assert.deepEqual(Buffer.from(await recovered.arrayBuffer()), modules.get(path));
	for (const name of [previous.name, release.name]) {
		const hit = await (await storage.open(name)).match(path);
		assert.deepEqual(Buffer.from(await hit.arrayBuffer()), modules.get(path));
	}
});

test('no-store skips song repair and a full cache still lets verified music play online', async () => {
	const modules = withRecordings();
	const path = [...modules.keys()].find(p => p.endsWith('/score-heat.mp3'));
	const storage = fakeCaches();
	const release = hologramRelease(storage, NEW_ID, modules, recordedLoaders);
	await lifecycle((await release.install()).handlers, 'activate');
	const cache = await storage.open(release.name);
	const reads = [];
	const { handlers } = release.worker(async (key, request) => {
		reads.push([key, request.cache]);
		return response(200, 'audio/mpeg', { body: modules.get(path) });
	});
	const request = new FakeRequest(path, { cache: 'no-store' });
	const bypass = { request, respondWith(p) { this.promise = p; } };
	handlers.fetch(bypass);
	assert.equal((await bypass.promise).status, 200);
	assert.deepEqual(reads, [[path, 'no-store']]);
	assert.equal(await cache.delete(path), true);
	const writes = [];
	cache.put = async key => { writes.push(key); throw new Error('full'); };
	const reply = await navigate(handlers, path + '?retry=7', 'cors');
	assert.deepEqual(Buffer.from(await reply.arrayBuffer()), modules.get(path));
	assert.deepEqual(reads.at(-1), [path, 'reload']);
	assert.deepEqual(writes, [path]);
	assert.equal(await cache.match(path), undefined);
});

test('recordings from the deferred tab survive takeover and a damaged copy is repaired only from verified bytes', async () => {
	const modules = withRecordings();
	const path = [...modules.keys()].find(p => p.endsWith('/score-heat.mp3'));
	const song = modules.get(path);
	const oldSong = [...modules.entries()].find(([p]) => p.endsWith('/score-ribbon.mp3'))[1];
	const priorPath = '/pkg/' + hash(oldSong) + '/score-heat.mp3';
	const prior = new Map(modules);
	prior.delete(path);
	prior.set(priorPath, oldSong);
	const storage = fakeCaches();
	const previous = hologramRelease(storage, '000000000001', prior, recordedLoaders);
	const release = hologramRelease(storage, NEW_ID, modules, recordedLoaders);
	await lifecycle((await previous.install()).handlers, 'activate');
	await lifecycle((await release.install()).handlers, 'activate');
	assert.deepEqual(await storage.keys(), [release.name]);
	const cache = await storage.open(release.name);
	const offline = release.worker(async () => { throw new Error('offline'); });
	const check = async (worker, name, expected) => {
		const result = await navigate(worker.handlers, name, 'cors');
		assert.deepEqual(Buffer.from(await result.arrayBuffer()), expected);
	};
	await check(offline, priorPath, oldSong);
	await check(offline, path, song);
	const short = song.subarray(0, -1024);
	await cache.put(path, response(200, 'audio/mpeg', { body: short }));
	const reads = [];
	let body = oldSong;
	const repair = release.worker(async (p, request) => {
		reads.push([p, request.cache]);
		return response(200, 'audio/mpeg', { body });
	});
	await assert.rejects(navigate(repair.handlers, path, 'cors'), /incomplete/);
	assert.equal((await (await cache.match(path)).arrayBuffer()).byteLength, short.length);
	body = song;
	await check(repair, path, song);
	assert.deepEqual(reads, [[path, 'reload'], [path, 'reload']]);
	await check(offline, path, song);
	await check(offline, priorPath, oldSong);
});

test('a damaged song for an older open tab still plays verified online bytes when its repair cannot be saved', async () => {
	const modules = withRecordings();
	const name = [...modules.keys()].find(p => p.endsWith('/field-ribbon.mp3'));
	const song = modules.get(name);
	const priorSong = [...modules.entries()].find(([p]) => p.endsWith('/field-deck.mp3'))[1];
	const path = '/pkg/' + hash(priorSong) + '/field-ribbon.mp3';
	const prior = new Map(modules);
	prior.delete(name);
	prior.set(path, priorSong);
	const storage = fakeCaches();
	const older = hologramRelease(storage, '000000000001', prior, recordedLoaders);
	const current = hologramRelease(storage, NEW_ID, modules, recordedLoaders);
	await lifecycle((await older.install()).handlers, 'activate');
	await lifecycle((await current.install()).handlers, 'activate');
	const cache = await storage.open(current.name);
	const reads = [], writes = [];
	let body = song;
	const { handlers } = current.worker(async (key, request) => {
		reads.push([key, request.cache]);
		return response(200, 'audio/mpeg', { body });
	});
	const play = async (worker, key, content) => {
		const reply = await navigate(worker, key, 'cors');
		assert.deepEqual(Buffer.from(await reply.arrayBuffer()), content);
	};
	await play(handlers, path, priorSong);
	assert.deepEqual(reads, []);
	const damaged = priorSong.subarray(0, -113);
	await cache.put(path, response(200, 'audio/mpeg', { body: damaged }));
	const put = cache.put.bind(cache);
	let full = true;
	cache.put = async (key, value) => {
		writes.push(key);
		if (full) throw new Error('Cache quota exceeded');
		await put(key, value);
	};
	await assert.rejects(navigate(handlers, path, 'cors'), /incomplete/);
	assert.deepEqual(writes, []);
	body = priorSong;
	await play(handlers, path + '?retry=3', priorSong);
	assert.deepEqual(writes, [path]);
	assert.deepEqual(Buffer.from(await (await cache.match(path)).arrayBuffer()), damaged);
	await play(handlers, name, song);
	full = false;
	await play(handlers, path, priorSong);
	assert.deepEqual(reads, Array(3).fill([path, 'reload']));
	assert.deepEqual(writes, [path, path]);
	assert.equal(await cache.match(path + '?retry=3'), undefined);
	const offline = current.worker(async () => { throw new Error('offline'); });
	await play(offline.handlers, path, priorSong);
	await play(offline.handlers, name, song);
});

test('Later in one tab, Reload in another: the new worker serves exactly one prior set of five packaged modules', async () => {
	const storage = fakeCaches();
	const prior = packagedModules('prior');
	const current = packagedModules();
	const first = hologramRelease(storage, '000000000001', prior);
	const second = hologramRelease(storage, NEW_ID, current);
	const third = hologramRelease(storage, '00000000000b', packagedModules('next'));
	await lifecycle((await first.install()).handlers, 'activate');
	const waiting = await second.install();
	const offline = async () => { throw new Error('offline'); };
	const original = first.worker(offline);
	for (const path of current.keys()) await assert.rejects(navigate(original.handlers, path, 'cors'), /offline/);
	await message(waiting.handlers, { type: 'activate-now' });
	assert.equal(waiting.skipped.count, 1);
	await lifecycle(waiting.handlers, 'activate');
	assert.deepEqual(await storage.keys(), [second.name]);
	const restarted = second.worker(offline);
	const page = await (await navigate(restarted.handlers, '/')).text();
	for (const [path, source] of [...prior, ...current]) {
		assert.equal(page.includes(path), current.has(path));
		for (const suffix of ['', '?retry=2']) {
			const reply = await navigate(restarted.handlers, path + suffix, 'cors');
			assert.equal(hash(await reply.text()), hash(source), path + suffix);
		}
		assert.equal(await storage.match(path + '?retry=2'), undefined);
		await assert.rejects(navigate(restarted.handlers, path + '?retry=2&x=1', 'cors'), /offline/);
	}
	await lifecycle((await third.install()).handlers, 'activate');
	assert.deepEqual(await storage.keys(), [third.name]);
	const latest = third.worker(offline);
	for (const path of prior.keys()) {
		assert.equal(await storage.match(path), undefined);
		await assert.rejects(navigate(latest.handlers, path + '?retry=2', 'cors'), /offline/);
	}
	for (const [path, source] of current) {
		assert.equal(hash(await (await navigate(latest.handlers, path, 'cors')).text()), hash(source));
	}
});

function fixtureModules(version) {
	return new Map(moduleNames.map(name => [`/pkg/${version}/${name}`, version + name]));
}

test('a split page cannot install a partial or extra set even when its precache agrees', async () => {
	const complete = fixtureModules('aaaaaaaaaaaa');
	for (const paths of [
		[...complete].slice(0, 2),
		...[...complete.keys()].map(missing => [...complete].filter(([path]) => path !== missing)),
		[...complete, ['/pkg/bbbbbbbbbbbb/scenery.mjs', 'duplicate']],
		[...complete, ['/pkg/bbbbbbbbbbbb/unknown.mjs', 'extra']],
	]) {
		const storage = fakeCaches();
		await oldCopy(storage);
		const staged = hologramRelease(storage, NEW_ID, new Map(paths), splitLoaders);
		await assert.rejects(staged.install(), /incomplete/);
		assert.deepEqual(await storage.keys(), [OLD]);
	}
});

test('a split release keeps both legacy modules offline but never retains part of a damaged split release', async () => {
	for (const damaged of [false, true]) {
		const storage = fakeCaches();
		const prior = fixtureModules('aaaaaaaaaaaa');
		if (!damaged) {
			for (const path of [...prior.keys()].slice(2)) prior.delete(path);
		}
		const first = hologramRelease(storage, '000000000001', prior);
		await lifecycle((await first.install()).handlers, 'activate');
		const old = storage.named.get(first.name);
		if (damaged) await old.put('/pkg/aaaaaaaaaaaa/acoustics.mjs', response(200, 'text/html'));
		const second = hologramRelease(storage, NEW_ID, fixtureModules('bbbbbbbbbbbb'));
		await lifecycle((await second.install()).handlers, 'activate');
		assert.deepEqual(await storage.keys(), [second.name]);
		const offline = second.worker(async () => { throw new Error('offline'); });
		for (const [path, source] of prior) {
			const retry = navigate(offline.handlers, path + '?retry=2', 'cors');
			if (damaged) await assert.rejects(retry, /offline/);
			else assert.equal(await (await retry).text(), source);
		}
	}
});

test('retention never splices a damaged pair, imports undeclared scripts or overwrites a current response', async () => {
	const renderer = '/pkg/aaaaaaaaaaaa/hologram.mjs';
	const shared = '/pkg/bbbbbbbbbbbb/detector.mjs';
	const extra = '/pkg/cccccccccccc/hologram.mjs';
	const next = '/pkg/dddddddddddd/hologram.mjs';
	for (const fault of ['missing', 'html', 'redirect', 'no-store', null]) {
		const storage = fakeCaches();
		const first = hologramRelease(storage, '000000000001', new Map([[renderer, 'prior'], [shared, 'old detector']]));
		await lifecycle((await first.install()).handlers, 'activate');
		const old = storage.named.get(first.name);
		await old.put(extra, response(200, 'text/javascript'));
		await old.put(renderer + '?retry=2', response(200, 'text/javascript', { body: 'stale' }));
		if (fault === 'missing') await old.delete(shared);
		if (fault === 'html') await old.put(shared, response(200, 'text/html'));
		if (fault === 'redirect') await old.put(shared, response(200, 'text/javascript', { redirected: true }));
		if (fault === 'no-store') (await old.match(shared)).headers.set('cache-control', 'no-store');
		const second = hologramRelease(storage, NEW_ID, new Map([[next, 'current'], [shared, 'new detector']]));
		const staged = await storage.open(NEW);
		await staged.put(extra, response(200, 'text/javascript'));
		await lifecycle((await second.install()).handlers, 'activate');
		const fresh = second.worker(async () => response(404, 'text/plain'));
		assert.equal((await navigate(fresh.handlers, extra, 'cors')).status, 404);
		assert.equal(await (await navigate(fresh.handlers, shared, 'cors')).text(), 'new detector');
		const result = await navigate(fresh.handlers, renderer + '?retry=2', 'cors');
		assert.equal(result.status, fault ? 404 : 200, fault);
		if (!fault) assert.equal(await result.text(), 'prior');
	}
});

test('a failed write of a retained module rolls back only the staged update', async () => {
	const storage = fakeCaches();
	const detector = '/pkg/000000000001/detector.mjs';
	const first = hologramRelease(storage, '000000000001', new Map([['/pkg/000000000001/hologram.mjs', 'prior'], [detector, 'detector']]));
	await lifecycle((await first.install()).handlers, 'activate');
	const second = hologramRelease(storage, NEW_ID, new Map([['/pkg/000000000002/hologram.mjs', 'next'], ['/pkg/000000000002/detector.mjs', 'changed']]));
	const staged = await storage.open(NEW);
	const put = staged.put.bind(staged);
	staged.put = async (path, reply) => {
		if (key(path) === absolute(detector)) throw new Error('storage full');
		return put(path, reply);
	};
	await assert.rejects(second.install(), /storage full/);
	assert.deepEqual(await storage.keys(), [first.name]);
	assert.equal(await (await storage.match(detector)).text(), 'detector');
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
