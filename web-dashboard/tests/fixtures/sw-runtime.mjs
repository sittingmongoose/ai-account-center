// The node tests run the packaged Rust worker against fake fetch/caches.
import { createHash } from 'node:crypto';
import fs from 'node:fs';

const uiDir = new URL('../../../dist/ui/', import.meta.url);

/** Read and check the shipped runtime before evaluating it. */
export function runtimeSource() {
	const runtimeUrl = new URL('sw-runtime.js', uiDir);
	if (!fs.existsSync(runtimeUrl)) {
		throw new Error(
			'dist/ui/sw-runtime.js is missing: build the dashboard first (cargo run -p aac-xtask -- build ui).'
		);
	}
	const runtime = fs.readFileSync(runtimeUrl);
	const manifest = JSON.parse(fs.readFileSync(new URL('ui-build-manifest.json', uiDir), 'utf8'));
	const entry = manifest.files?.find((file) => file.path === 'sw-runtime.js');
	if (!entry || entry.bytes !== runtime.length || entry.sha256 !== createHash('sha256').update(runtime).digest('hex')) {
		throw new Error('The packaged sw-runtime.js does not match ui-build-manifest.json.');
	}
	return runtime.toString('utf8');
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
