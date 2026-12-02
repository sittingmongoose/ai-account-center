// Execute the served worker and fetch every precache entry from the running fixture server.
import assert from 'node:assert/strict';
import vm from 'node:vm';
import { workerGlobals } from '../../../../web-dashboard/tests/fixtures/sw-runtime.mjs';

const origin = process.argv[2];
const readScript = async (path) => {
	const response = await fetch(new URL(path, origin));
	assert.equal(response.status, 200, path);
	return response.text();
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
		async open(name) {
			const entries = new Set();
			copies.set(name, entries);
			return {
				async put(request, response) {
					await response.arrayBuffer();
					entries.add(new URL(request.url ?? request, origin).href);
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
