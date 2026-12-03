import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const dir = path.dirname(fileURLToPath(import.meta.url));
const src = fs.readFileSync(path.join(dir, '../leptos/src/frame.rs'), 'utf8');
const impl = src.split('#[cfg(test)]')[0];

test('Later remembers the dismissed build id', () => {
	assert.match(impl, /dismissed_build/, 'the dismissed id is remembered');
	const start = impl.indexOf('fn should_offer(');
	assert.notEqual(start, -1, 'fn should_offer is present');
	const body = impl.slice(start, impl.indexOf('\n}', start));
	assert.match(body, /served\s*!=\s*dismissed/, 'the poll offers only a different build');
});
