import assert from 'node:assert/strict';
import vm from 'node:vm';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { workerGlobals } from '../../../../web-dashboard/tests/fixtures/sw-runtime.mjs';

const [origin, manifestPath] = process.argv.slice(2);
const manifest = JSON.parse(readFileSync(manifestPath, 'utf8'));
const files = new Map(manifest.files.map((entry) => [entry.path, entry]));
const frameRoutes = new Set(['/', '/app/home', '/app/analytics', '/app/accounts', '/app/status', '/app/scoreboard']);

async function readVerified(path, response) {
	const expected = files.get(frameRoutes.has(path) ? 'app/index.html' : path.slice(1));
	assert.ok(expected, `manifest names ${path}`);
	const bytes = Buffer.from(await response.arrayBuffer());
	assert.equal(bytes.length, expected.bytes, `${path} manifest length`);
	assert.equal(createHash('sha256').update(bytes).digest('hex'), expected.sha256, `${path} manifest SHA-256`);
	return bytes;
}

const readScript = async (path) => {
	const response = await fetch(new URL(path, origin));
	assert.equal(response.status, 200, path);
	return (await readVerified(path, response)).toString('utf8');
};
const loader = await readScript('/sw.js');
const runtime = await readScript('/sw-runtime.js');
const handlers = new Map();
const copies = new Map();
const scope = {
	...workerGlobals(),
	URL, URLSearchParams, Headers, Response, fetch,
	Request: class extends Request {
		constructor(address, init) { super(new URL(address, origin), init); }
	},
	location: { origin },
	caches: {
		async keys() { return [...copies.keys()]; },
		async open(name) {
			const entries = copies.get(name) ?? new Set();
			copies.set(name, entries);
			return {
				async keys() { return [...entries].map(url => new scope.Request(url)); },
				async put(request, response) {
					const url = new URL(request.url ?? request, origin);
					await readVerified(url.pathname, response);
					entries.add(url.href);
				},
			};
		},
		async delete(name) { return copies.delete(name); },
	},
	addEventListener: (type, handler) => handlers.set(type, handler),
};
scope.self = scope;
const context = vm.createContext(scope);
scope.importScripts = (path) => {
	assert.equal(path, './sw-runtime.js');
	vm.runInContext(runtime, context);
};
vm.runInContext(loader, context);
const waits = [];
handlers.get('install')({ waitUntil: (work) => waits.push(work) });
assert.ok(waits.length > 0, 'install must wait for the precache');
await Promise.all(waits);
assert.ok(scope.PRECACHE.includes('/bridge.js'), 'the loader must name its packaged precache');
assert.deepEqual(
	[...copies.get(`aac-shell-${scope.BUILD_ID}`)].sort(),
	Array.from(scope.PRECACHE, (route) => new URL(route, origin).href).sort(),
);
