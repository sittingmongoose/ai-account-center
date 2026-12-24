import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { startRustBuilder } from './browser/rust-home-builder.mjs';

const STUB = `#!${process.execPath}
const fs = require('node:fs');
const http = require('node:http');
const path = require('node:path');
let head = '';
process.stdin.on('data', (chunk) => {
	head += chunk;
	if (!head.includes('\\n')) return;
	process.stdin.removeAllListeners('data');
	process.stdin.resume();
	const { ccsDir, socketPath } = JSON.parse(head);
	const file = path.join(ccsDir, 'claude-desktop-profiles.json');
	let first = null;
	http.createServer((request, response) => {
		request.resume();
		const answer = (status, body, headers = {}) => { response.writeHead(status, headers); response.end(JSON.stringify(body)); };
		if (request.url !== '/internal/home-inputs' || request.headers['x-aac-home-answer'] !== 'details') return answer(404, {}, { 'x-aac-decline': 'not a details request' });
		const id = request.headers['x-aac-details-id'];
		if (id === 'declined') return answer(404, {}, { 'x-aac-decline': 'the profiles file is damaged' });
		first ??= fs.openSync(file, 'r');
		const held = Buffer.alloc(65536);
		answer(200, {
			id,
			stamp: String(fs.statSync(file, { bigint: true }).ctimeNs),
			held: held.toString('utf8', 0, fs.readSync(first, held, 0, held.length, 0)),
			current: fs.readFileSync(file, 'utf8'),
			files: fs.readdirSync(ccsDir).filter((name) => name.startsWith('claude-desktop-profiles')),
		});
	}).listen(socketPath);
});
process.stdin.on('end', () => process.exit(0));
`;

const withBuilder = async (t) => {
	const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-kit-stub-'));
	const binary = path.join(dir, 'stub.cjs');
	fs.writeFileSync(binary, STUB, { mode: 0o755 });
	const builder = await startRustBuilder(binary);
	t.after(() => {
		builder.stop();
		fs.rmSync(dir, { recursive: true, force: true });
	});
	return builder;
};

const input = (id, ...profiles) => ({ id, dashboard: { accounts: [] }, profiles: profiles.map((profile) => ({ id: profile })), contextHeader: '', platform: 'mac' });

test('the profiles file is not written again when nothing changed', async (t) => {
	const builder = await withBuilder(t);
	const first = await builder.details(input('a', 'one'));
	const second = await builder.details(input('a', 'one'));
	assert.equal(second.stamp, first.stamp);
});

test('a reader of the profiles file keeps a whole file while it is replaced', async (t) => {
	const builder = await withBuilder(t);
	const before = await builder.details(input('a', 'one'));
	const after = await builder.details(input('a', 'one', 'two'));
	assert.equal(after.held, before.current);
	assert.deepEqual(JSON.parse(after.current).profiles.map((row) => row.id), ['one', 'two']);
	assert.deepEqual(after.files, ['claude-desktop-profiles.json']);
});

test('a declined details request leaves the reason of the server', async (t) => {
	const builder = await withBuilder(t);
	assert.equal(await builder.details(input('declined', 'one')), null);
	assert.equal(builder.stats.detailsDecline, 'the profiles file is damaged');
	assert.notEqual(await builder.details(input('a', 'one')), null);
	assert.equal(builder.stats.detailsDecline, '');
});
