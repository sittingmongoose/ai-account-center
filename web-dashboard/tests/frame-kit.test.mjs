// The frame kit must enforce the behaviours it names (review L4): the U1 sheet check must fail
// when there is no pinned thread, not pass silently, and the L1 Details-beside-a-left-rail rule
// needs a rect check. Guards the kits statically (browsers are not run tonight).
import test from 'node:test';
import { EventEmitter } from 'node:events';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import * as requestFailures from './browser/request-failures.mjs';
import * as consistent from './browser/upgrade/consistent.check.mjs';

const dir = path.dirname(fileURLToPath(import.meta.url));
const frame = fs.readFileSync(path.join(dir, 'browser/checks/frame.check.mjs'), 'utf8');
const accounts = fs.readFileSync(path.join(dir, 'browser/checks/accounts-frame.check.mjs'), 'utf8');

test('the U1 sheet check fails without a pinned thread', () => {
	assert.equal(frame.includes("if (await t.page.$('.pin-row'))"), false, 'the sheet check must not skip silently');
	assert.match(frame, /t\.check\([^)]*pinned thread to open/, 'absence of a pinned row fails the check');
});

test('Details beside a left rail has a rect check', () => {
	assert.match(accounts, /Details reaches the right edge beside a left rail/, 'accounts-frame checks Details on the strip-left pose');
	assert.match(accounts, /\.details/, 'the check measures the Details panel');
	assert.match(accounts, /0,0,34,84/, 'the strip-left insets');
});

function requestAudit() {
	const origin = 'http://127.0.0.1:8090';
	const page = new EventEmitter();
	const events = [];
	const failedRequest = (path, error) => ({
		url: () => new URL(path, origin).href,
		failure: () => ({ errorText: error }),
	});
	page.on('requestfailed', (request) => events.push({ url: request.url(), error: request.failure().errorText }));
	const t = {
		page,
		run: { baseURL: origin, events: { failedRequests: events } },
		requestStart: 0,
		noFailedRequests(_name, { allow = [] } = {}) {
			const bad = events.slice(this.requestStart).filter((event) => !allow.some((rule) => rule.test(event.url)));
			this.requestStart = events.length;
			return bad.length === 0;
		},
	};
	return { t, fail: (request) => page.emit('requestfailed', request), failedRequest };
}

test('the CSP allowance requires the expected transport error at its URL', () => {
	const { t, fail, failedRequest } = requestAudit();
	requestFailures.checkRequestFailures('csp', ['/api/private'])(t);
	fail(failedRequest('/api/private', 'csp'));
	assert.equal(t.noFailedRequests(), true);
	fail(failedRequest('/api/private', 'net::ERR_ABORTED'));
	assert.equal(t.noFailedRequests(), false);

	fail(failedRequest('/api/private', 'csp'));
	fail(failedRequest('/api/private', 'net::ERR_ABORTED'));
	t.run.events.failedRequests.at(-1).cancelledBy = 'its frame’s next document committed';
	assert.equal(t.noFailedRequests(), true);
});

test('a recorded abort cannot excuse another request with the same URL and error', async () => {
	const { t, fail, failedRequest } = requestAudit();
	const expected = failedRequest('/api/views/analytics', 'net::ERR_ABORTED');
	const unrelated = failedRequest('/api/views/analytics', 'net::ERR_ABORTED');
	const accepts = (request) => request === expected;
	await requestFailures.recordRequestFailures(t, () => fail(expected), accepts);
	assert.equal(requestFailures.checkRecordedRequestFailures(t), true);
	await requestFailures.recordRequestFailures(t, () => {
		fail(expected);
		fail(unrelated);
	}, accepts);
	assert.equal(requestFailures.checkRecordedRequestFailures(t), false);
	fail(expected);
	assert.equal(requestFailures.checkRecordedRequestFailures(t), false);
});

test('the upgrade plan omits four historical scenarios without the matching packaged UIs', () => {
	const skipped = [];
	const reportSkip = (name, setting) => skipped.push({ name, setting });
	try {
		consistent.configureHistoricalTests?.({}, reportSkip);
		assert.equal(skipped.length, 4);
		assert.equal(skipped.filter(({ setting }) => setting === 'previousUi').length, 1);
		assert.equal(skipped.filter(({ setting }) => setting === 'fix1Ui').length, 3);
		assert.ok(skipped.every(({ name }) => !(name in consistent.tests)));
		assert.ok('a replacement script missing its MIME leaves Home usable after repair and reload' in consistent.tests);

		const previousOnly = [];
		consistent.configureHistoricalTests({ previousUi: 'retained-ui' }, (name) => previousOnly.push(name));
		assert.equal(previousOnly.length, 3);
		assert.ok(skipped.find(({ setting }) => setting === 'previousUi').name in consistent.tests);
	} finally {
		consistent.configureHistoricalTests?.({ previousUi: 'retained-ui', fix1Ui: 'retained-ui' }, reportSkip);
	}
});
