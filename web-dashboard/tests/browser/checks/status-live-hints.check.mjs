import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const LEPTOS = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../leptos');
const DESIGN = JSON.parse(fs.readFileSync(path.join(LEPTOS, 'fixtures', 'status-design-view.json'), 'utf8'));
const DESKTOP = { viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 };

function fakeSocket() {
	const sockets = [];
	window.__hints = {
		sockets,
		open() { for (const s of sockets) s.onopen && s.onopen({}); },
		send(text) { for (const s of sockets) s.onmessage && s.onmessage({ data: text }); },
	};
	window.WebSocket = class {
		constructor(url) { this.url = url; this.closed = false; sockets.push(this); }
		close() { this.closed = true; }
		send() {}
	};
}

async function answeredStatus(t) {
	const view = structuredClone(DESIGN);
	view.refresh.pollSeconds = 600;
	const state = { reads: 0, refusing: false, held: null };
	await t.page.route((u) => new URL(u).pathname === '/api/status', async (route) => {
		state.reads++;
		if (state.refusing) {
			return route.fulfill({ status: 403, json: { error: 'signin_required', message: 'These tabs need dashboard sign-in turned on.' } });
		}
		return route.fulfill({ json: view });
	});
	return {
		get reads() { return state.reads; },
		refuse() { state.refusing = true; },
		allow() { state.refusing = false; },
	};
}

const count = (t) => t.page.evaluate(() => window.__hints.sockets.length);
const send = (t, text) => t.page.evaluate((value) => window.__hints.send(value), text);
const dispatch = (t, event) => t.page.evaluate((name) => window.dispatchEvent(new Event(name)), event);

async function readsReach(t, status, n) {
	const deadline = Date.now() + 5000;
	while (status.reads < n && Date.now() < deadline) {
		await new Promise((resolve) => setTimeout(resolve, 25));
	}
	await t.equal(`the Node fixture counted ${n} reads`, status.reads, n);
}

export const tests = {
	async 'status: each hint, shown-again and online reads once; other messages read nothing'(t) {
		await t.newContext({ ...DESKTOP, serviceWorkers: 'block' });
		await t.page.addInitScript(fakeSocket);
		await t.app.signIn();
		const status = await answeredStatus(t);
		await t.goto('/app/status?e2e', { settleMs: 300 });
		await t.until('Status is drawn', () => !!document.querySelector('.status-grid') && !document.querySelector('.boot-splash'), null, { timeout: 60000, hard: true });
		await t.until('the page opened its hint socket', () => window.__hints.sockets.length > 0, null, { timeout: 15000, hard: true });

		let base = status.reads;
		await t.page.evaluate(() => window.__hints.open());
		await readsReach(t, status, base + 1);
		await t.page.waitForTimeout(500);
		await t.equal('one read on the socket opening', status.reads, base + 1);
		base = status.reads;

		await send(t, JSON.stringify({ type: 'status-changed' }));
		await readsReach(t, status, base + 1);
		await t.page.waitForTimeout(500);
		await t.equal('one read for one status-changed hint', status.reads, base + 1);

		await send(t, JSON.stringify({ type: 'status-changed' }));
		await readsReach(t, status, base + 2);
		await t.page.waitForTimeout(500);
		await t.equal('a second hint reads once more, not twice', status.reads, base + 2);
		base = status.reads;

		await send(t, JSON.stringify({ type: 'something-else' }));
		await send(t, 'not json');
		await t.page.waitForTimeout(900);
		await t.equal('a message that is not a status-changed hint reads nothing', status.reads, base);

		await dispatch(t, 'aac-shown');
		await readsReach(t, status, base + 1);
		await t.page.waitForTimeout(500);
		await t.equal('shown again reads once', status.reads, base + 1);

		await dispatch(t, 'online');
		await readsReach(t, status, base + 2);
		await t.page.waitForTimeout(500);
		await t.equal('back online reads once', status.reads, base + 2);
	},

	async 'status: a refusal stops every automatic re-read; the header Refresh still asks'(t) {
		await t.newContext({ ...DESKTOP, serviceWorkers: 'block' });
		await t.page.addInitScript(fakeSocket);
		await t.app.signIn();
		const status = await answeredStatus(t);
		await t.goto('/app/status?e2e', { settleMs: 300 });
		await t.until('Status is drawn', () => !!document.querySelector('.status-grid') && !document.querySelector('.boot-splash'), null, { timeout: 60000, hard: true });
		await t.until('the page opened its hint socket', () => window.__hints.sockets.length > 0, null, { timeout: 15000, hard: true });
		await t.page.evaluate(() => window.__hints.open());
		await t.page.waitForTimeout(800);

		status.refuse();
		let base = status.reads;
		await send(t, JSON.stringify({ type: 'status-changed' }));
		await readsReach(t, status, base + 1);
		await t.until('the refusal is on screen', () => /sign-in turned on/i.test(document.body.textContent), null, { timeout: 10000, hard: true });

		base = status.reads;
		await send(t, JSON.stringify({ type: 'status-changed' }));
		await send(t, JSON.stringify({ type: 'status-changed' }));
		await dispatch(t, 'aac-shown');
		await dispatch(t, 'online');
		await t.page.waitForTimeout(1200);
		await t.equal('hints, shown-again and online add no read after a refusal', status.reads, base);

		status.allow();
		await t.page.locator('.chrome .refresh-btn').click();
		await readsReach(t, status, base + 1);
		await t.until('the refused banner clears on the good read', () => !/sign-in turned on/i.test(document.body.textContent), null, { timeout: 10000, hard: true });
		base = status.reads;
		await send(t, JSON.stringify({ type: 'status-changed' }));
		await readsReach(t, status, base + 1);
		await t.equal('after a good read the hint reads again', status.reads, base + 1);
		await t.check('the recording socket replaced the real one', (await count(t)) > 0);
		await t.noConsoleErrors('console: only the stubbed refusal', { allow: [/status of 403/] });
		await t.app.provokedRequests([/\/api\/status$/], 'the stubbed refusal (403)');
	},
};
