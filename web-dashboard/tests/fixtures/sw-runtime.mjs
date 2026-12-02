// The service worker's runtime as the build writes it: crates/aac-sw compiled to WebAssembly and inlined into
// web-dashboard/public/sw-runtime.js by `cargo run -p aac-xtask -- build ui` (ui:validate builds before these tests).
// The node tests run that real worker against fake fetch/caches, so a missing build fails them instead of skipping.
import fs from 'node:fs';

const runtimeUrl = new URL('../../public/sw-runtime.js', import.meta.url);

/** The built runtime's source; throws (and so fails the test) when the dashboard has not been built. */
export function runtimeSource() {
	if (!fs.existsSync(runtimeUrl)) {
		throw new Error(
			'web-dashboard/public/sw-runtime.js is missing: build the dashboard first (cargo run -p aac-xtask -- build ui).'
		);
	}
	return fs.readFileSync(runtimeUrl, 'utf8');
}

/** What a worker scope offers the runtime beyond the language's own globals (wasm-bindgen's glue reads these). */
export const workerGlobals = () => ({ TextDecoder, TextEncoder, atob, console });

/**
 * The worker's bare offline page (first visit while offline), read from its one source: the `OFFLINE_PAGE` literal in
 * crates/aac-sw/src/policy.rs (a `concat!` of plain string literals).
 */
export function offlinePage() {
	const source = fs.readFileSync(new URL('../../../crates/aac-sw/src/policy.rs', import.meta.url), 'utf8');
	const block = /pub const OFFLINE_PAGE: &str = concat!\(([\s\S]*?)\r?\n\);/.exec(source);
	if (!block) throw new Error('crates/aac-sw/src/policy.rs no longer defines OFFLINE_PAGE as a concat! of literals.');
	return [...block[1].matchAll(/"((?:[^"\\]|\\.)*)"/g)].map((m) => JSON.parse(`"${m[1]}"`)).join('');
}
