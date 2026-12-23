import { createHash, webcrypto } from 'node:crypto';
import fs from 'node:fs';

const uiDir = new URL('../../../dist/ui/', import.meta.url);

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

export const workerGlobals = () => ({ AbortController, TextDecoder, TextEncoder, atob, console, crypto: webcrypto });

export function offlinePage() {
	const source = fs.readFileSync(new URL('../../../crates/aac-sw/src/policy.rs', import.meta.url), 'utf8');
	const block = /pub const OFFLINE_PAGE: &str = concat!\(([\s\S]*?)\r?\n\);/.exec(source);
	if (!block) throw new Error('crates/aac-sw/src/policy.rs no longer defines OFFLINE_PAGE as a concat! of literals.');
	return [...block[1].matchAll(/"((?:[^"\\]|\\.)*)"/g)].map((m) => JSON.parse(`"${m[1]}"`)).join('');
}
