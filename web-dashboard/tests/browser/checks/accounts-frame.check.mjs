
import { fakeServer, serve, changes, dashboard, updateJob } from '../accounts-fixture.mjs';
import { readFileSync } from 'node:fs';

const COMPUTERS = JSON.parse(readFileSync(new URL('../../../public/computers.json', import.meta.url), 'utf8'));
const HOST_IDS = Object.keys(COMPUTERS);
const appsOf = (job) => [...new Set(job.results.map((r) => r.appId))];
const HOST_LABELS = Object.fromEntries(HOST_IDS.map((id) => [id, COMPUTERS[id].label]));

async function open(t, server, { width = 1440, height = 900, phone = false, duo = false, safe = '' } = {}) {
	await t.newContext(phone
		? { viewport: { width, height }, ...(duo ? { screen: { width: 466, height: 678 } } : {}), isMobile: true, hasTouch: true, serviceWorkers: 'block' }
		: { viewport: { width, height }, ...(duo ? { screen: { width: 466, height: 678 } } : {}), serviceWorkers: 'block' });
	await t.app.signIn();
	await serve(t, server);
	await t.goto(`/app/accounts?e2e${safe ? `&safe=${safe}` : ''}`, { settleMs: 300 });
	await t.until('the Accounts page is drawn from the dashboard', () => document.querySelectorAll('.prov[data-provider]').length >= 9, null, { timeout: 45000, hard: true });
}

const row = (id) => `.acc-item[data-row="${id}"]`;

async function step3SignInAgain(t, size) {
	const server = fakeServer({ loginsStep3: true });
	await open(t, server, size);
	for (const id of ['codex:one', 'codex:two']) {
		const again = `${row(id)} [data-probe="signin-again:${id}"]`;
		await t.until(`${id} offers Sign in again`, (selector) => Boolean(document.querySelector(selector)), again, { timeout: 15000, hard: true });
		await t.equal(`${id} can be clicked`, await t.page.$eval(again, (el) => !el.disabled && el.getAttribute('aria-disabled') !== 'true'), true);
		await t.equal(`${id} offers it first`, await t.page.$eval(`${row(id)} .acc-acts [data-probe]`, (el) => el.dataset.probe), `signin-again:${id}`);
		await t.equal(`${id} keeps Remove`, await t.page.$$eval(`${row(id)} [data-probe="remove:${id}"]`, (els) => els.length), 1);
	}
	await t.page.click(`${row('codex:two')} [data-probe="signin-again:codex:two"]`);
	await t.until('the device code shows', () => document.querySelector('.prov[data-provider="codex"] .cb-text')?.textContent === 'WXYZ-67890', null, { timeout: 15000 });
	await t.equal('one sign-in request for that row', JSON.stringify(changes(server).map((r) => r.path)), JSON.stringify(['/api/accounts/codex%3Atwo/signin-again']));
	await t.check('no sideways scroll', await t.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1));
}

async function antigravitySavingElsewhere(t, size) {
	const server = fakeServer({ rich: true, antigravityComputer: { host: 'nas1', hostLabel: 'Nas1' } });
	await open(t, server, size);
	const id = 'antigravity:a1';
	const again = `${row(id)} [data-probe="signin-again:${id}"]`;
	const flow = '.prov[data-provider="antigravity"] .flow';
	await t.until('the row offers Sign in again', (selector) => Boolean(document.querySelector(selector)), again, { timeout: 15000, hard: true });
	await t.equal('it can be clicked', await t.page.$eval(again, (el) => !el.disabled && el.getAttribute('aria-disabled') !== 'true'), true);
	const tip = await t.page.$eval(again, (el) => el.closest('[title]')?.getAttribute('title') || '');
	await t.check('it says whose computer renews the login', /^Sign in again on Nas1; /.test(tip), tip);
	await t.page.click(again);
	await t.until('the Google sign-in page shows', (selector) => document.querySelector(`${selector} .cb-url`)?.textContent === 'https://accounts.google.com/o/oauth2/auth?fixture=a1', flow, { timeout: 15000 });
	await t.check('the flow has no sideways scroll', await t.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1));
	await t.page.fill(`${flow} .field-input`, '4/0AbCdEf-test-code');
	await t.page.click(`${flow} [data-probe="flow-submit:antigravity"]`);
	await t.until('it waits for the dashboard to save it', (selector) => /Saving the sign-in/.test(document.querySelector(`${selector} .flow-wait`)?.textContent || ''), flow, { timeout: 15000 });
	const ends = (end) => server.s.jobs.set('job_00000000000000ab', [{ id: 'job_00000000000000ab', provider: 'antigravity', kind: 'supervised-cli', mode: 'signin-again', accountId: id, profileName: 'a1', verification: null, result: null, error: null, ...end }]);
	return { flow, ends };
}

async function antigravitySignInElsewhere(t, size) {
	const { flow, ends } = await antigravitySavingElsewhere(t, size);
	const sentence = 'agy is not installed on Nas1. Nothing was changed.';
	ends({ state: 'failed', error: { code: 'agy_missing', message: sentence } });
	await t.until('the failure is said in the server\'s one sentence', ([selector, text]) => document.querySelector(`${selector} .flow-error`)?.textContent.includes(text), [flow, sentence], { timeout: 15000 });
	await t.check('the failure has no sideways scroll', await t.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1));
}

const ANTIGRAVITY_REMARKS = [
	['agy_own_login_not_updated', 'The account is signed in again in AAC, but agy\'s own login on Nas1 could not be updated and still holds the old sign-in.'],
	['other_login_kept', 'The account is signed in again in AAC, but the tool on Nas1 that this row reads keeps its own old login until you sign in there.'],
];

async function antigravitySignInWithARemark(t, size, [code, sentence]) {
	const { flow, ends } = await antigravitySavingElsewhere(t, size);
	ends({ state: 'succeeded', result: { accountId: 'antigravity:a1', email: null, plan: null }, remark: { code, message: sentence } });
	await t.until('it says the account is signed in again', (selector) => document.querySelector(`${selector} .flow-done`)?.textContent.includes('Signed in again'), flow, { timeout: 15000, hard: true });
	await t.equal('the remark stands where the refresh line would', await t.page.$eval(`${flow} .flow-body`, (el) => el.textContent), sentence);
	await t.equal('nothing says it did not finish', await t.page.$$eval(`${flow} .flow-error`, (els) => els.length), 0);
	await t.equal('nothing offers to start again', await t.page.$$eval(`${flow} [data-probe="flow-retry:antigravity"]`, (els) => els.length), 0);
	await t.check('the whole remark fits', await t.page.$eval(`${flow} .flow-body`, (el) => el.scrollWidth <= el.clientWidth + 1 && el.scrollHeight <= el.clientHeight + 1));
	await t.check('the remark has no sideways scroll', await t.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1));
}

const sortedBody = (body) => (body && typeof body === 'object' && !Array.isArray(body))
	? Object.fromEntries(Object.keys(body).sort().map((key) => [key, sortedBody(body[key])]))
	: Array.isArray(body) ? body.map(sortedBody) : body;

function measureUpdateTable(words = []) {
	const table = document.querySelector('[data-probe="update-card"] .upd-table');
	if (!table) return null;
	const drawn = (el) => { const r = el.getBoundingClientRect(); return r.width > 1 && r.height > 1 && el.checkVisibility({ visibilityProperty: true }); };
	const broken = [];
	const spill = [];
	const walker = document.createTreeWalker(table, NodeFilter.SHOW_TEXT);
	for (let node = walker.nextNode(); node; node = walker.nextNode()) {
		const el = node.parentElement;
		if (!el || !drawn(el)) continue;
		const box = el.closest('.ut-cell, .ut-host, .ut-app')?.getBoundingClientRect();
		for (const m of node.data.matchAll(/\S+/g)) {
			const range = document.createRange();
			range.setStart(node, m.index);
			range.setEnd(node, m.index + m[0].length);
			const rects = [...range.getClientRects()].filter((r) => r.width > 0);
			const lines = new Set(rects.map((r) => Math.round(r.top)));
			if (lines.size > 1) broken.push(m[0]);
			if (box && rects.some((r) => r.left < box.left - 0.5 || r.right > box.right + 0.5)) spill.push(m[0]);
		}
	}
	const headEls = [...table.querySelectorAll('.ut-host')];
	const heads = headEls.map((h) => h.getBoundingClientRect());
	const overlap = heads.some((a, i) => heads.some((b, j) => j > i && a.left < b.right - 0.5 && b.left < a.right - 0.5));
	const shown = (el) => {
		const out = [];
		if (!el) return '';
		const w = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
		for (let n = w.nextNode(); n; n = w.nextNode()) if (n.parentElement && drawn(n.parentElement)) out.push(n.data.trim());
		return out.filter(Boolean).join(' ');
	};
	const hosts = headEls.map((h) => shown(h));
	const headInfo = headEls.map((h) => ({ name: shown(h.querySelector('.ut-hname')), title: h.title, state: [...h.children].filter((c) => !c.matches('.ut-hname')).map(shown).filter(Boolean).join(' ') }));
	const ctx = document.createElement('canvas').getContext('2d');
	const rows = [...table.querySelectorAll('.ut-item')].map((item) => ({
		app: shown(item.querySelector('.ut-app')),
		cells: [...item.querySelectorAll('.ut-cell')].map((c) => {
			const r = c.getBoundingClientRect();
			const mid = (r.left + r.right) / 2;
			const at = headEls.findIndex((h) => { const b = h.getBoundingClientRect(); return mid >= b.left && mid <= b.right; });
			const word = [...c.querySelectorAll('.ut-w, .ut-t')].find(drawn);
			const widths = {};
			if (word) {
				const cs = getComputedStyle(word);
				ctx.font = `${cs.fontWeight} ${cs.fontSize} ${cs.fontFamily}`;
				for (const w of words) widths[w] = ctx.measureText(w).width;
			}
			return { text: shown(c), full: c.querySelector('.ut-w')?.textContent.trim() || '', label: c.getAttribute('aria-label') || '',
				name: headInfo[at]?.name || '', host: headInfo[at]?.title || '', col: r.width, widths,
				crit: c.classList.contains('w-crit'), warn: c.classList.contains('w-warn'), tip: c.title };
		}),
	}));
	const cut = [...table.querySelectorAll('.ut-host *, .ut-app *, .ut-app, .ut-cell, .ut-cell *')]
		.filter((el) => drawn(el) && el.textContent.trim() && getComputedStyle(el).overflow !== 'visible' && (el.scrollWidth > el.clientWidth + 1 || el.scrollHeight > el.clientHeight + 1))
		.map((el) => el.textContent.trim());
	return { broken, spill, overlap, cut, hosts, heads: headInfo, rows, compact: table.classList.contains('compact'), sideways: document.documentElement.scrollWidth > innerWidth + 1, appHead: shown(table.querySelector('.ut-head .ut-app')) };
}

const TABLE_HOSTS = ['mac', 'windows', ...HOST_IDS.filter((id) => id !== 'mac' && id !== 'windows')];
const SHORT_LABELS = (() => {
	const short = TABLE_HOSTS.map((id) => { const first = HOST_LABELS[id].split(/\s+/)[0] || ''; return [...first].length > 6 ? [...first].slice(0, 3).join('') : first; });
	return Object.fromEntries(TABLE_HOSTS.map((id, i) => [id, !short[i] || short.filter((s) => s === short[i]).length > 1 ? HOST_LABELS[id] : short[i]]));
})();
const hostByName = (name, compact) => TABLE_HOSTS.find((id) => name === (compact ? SHORT_LABELS[id] : HOST_LABELS[id])) || '';
const updateWords = (job) => job.results.filter((r) => r.status === 'updated' && r.version).flatMap((r) => [`→${r.version}`, `→ ${r.version}`]);

function updateHeadMismatches(m, job) {
	const bad = [];
	const compact = m?.compact !== false;
	const ids = job.scope ? TABLE_HOSTS.filter((id) => job.scope[id]) : TABLE_HOSTS;
	if ((m?.heads.length ?? -1) !== ids.length) bad.push(`${m?.heads.length} heads, expected ${ids.length}`);
	ids.forEach((id, i) => {
		const h = m?.heads[i];
		if (!h) return;
		const name = compact ? SHORT_LABELS[id] : HOST_LABELS[id];
		if (h.name !== name || h.title !== HOST_LABELS[id]) bad.push(`column ${i + 1}: shows "${h.name}" titled "${h.title}", expected "${name}" titled "${HOST_LABELS[id]}"`);
		const none = !job.results.some((r) => r.platform === id);
		const state = none ? (compact ? 'no results' : 'No results from this computer') : '';
		if (h.state !== state) bad.push(`column ${i + 1} (${HOST_LABELS[id]}): state "${h.state}", expected "${state}"`);
	});
	return bad;
}

function expectedUpdateCells(job, phone) {
	const want = new Map();
	for (const r of job.results) {
		const host = HOST_LABELS[r.platform];
		const catalog = /not registered yet/.test(r.message || '');
		const failed = r.status === 'failed' || r.status === 'restart_failed';
		const words = catalog
			? (r.status === 'restart_failed' ? ['updated models failed', 'updated, model refresh failed'] : ['models failed', 'model refresh failed'])
			: {
				current: ['✓', 'current'],
				updated: [`→${r.version}`, `→ ${r.version}`],
				action_required: ['quit', 'quit to finish'],
				failed: ['failed', r.diagnostics?.cause === 'installer_failed' ? 'installer failed' : 'failed'],
				restart_failed: ['failed', 'restart failed'],
				not_installed: ['absent', 'not installed'],
				unknown: /^Timed out/.test(r.message || '') ? ['timed out', 'timed out'] : ['unknown', 'unknown'],
			}[r.status];
		const tone = failed ? 'crit' : r.status === 'action_required' || (r.status === 'unknown' && /timed out/i.test(r.message || '')) ? 'warn' : '';
		want.set(`${r.appLabel} | ${host}`, { text: words[phone ? 0 : 1], tone, version: r.status === 'updated' ? r.version : '' });
	}
	return want;
}

function versionWords(c, w) {
	const width = c.widths[w.text];
	if (typeof width !== 'number') return [w.text];
	if (width > c.col) return ['updated'];
	return width >= c.col * 0.9 - 1 ? [w.text, 'updated'] : [w.text];
}

function updateCellMismatches(m, want) {
	const bad = [];
	const seen = new Set();
	const compact = m?.compact !== false;
	for (const r of m?.rows || []) {
		for (const c of r.cells) {
			const id = hostByName(c.name, compact);
			const key = `${r.app} | ${id ? HOST_LABELS[id] : `?${c.name}`}`;
			const w = want.get(key) || { text: '–', tone: '' };
			const tone = c.crit ? 'crit' : c.warn ? 'warn' : '';
			const texts = w.version ? versionWords(c, w) : [w.text];
			if (seen.has(key)) bad.push(`${key} drawn twice`);
			seen.add(key);
			if (!texts.includes(c.text) || tone !== w.tone) bad.push(`${key}: "${c.text}" ${tone || 'plain'}, expected "${texts.join('" or "')}" ${w.tone || 'plain'}`);
			if (w.version && c.label !== `Updated to ${w.version}`) bad.push(`${key}: label "${c.label}", expected "Updated to ${w.version}"`);
		}
	}
	const apps = [...new Set([...want.keys()].map((k) => k.split(' | ')[0]))];
	for (const app of apps) for (const id of HOST_IDS) if (!seen.has(`${app} | ${HOST_LABELS[id]}`)) bad.push(`${app} | ${HOST_LABELS[id]} not drawn`);
	return bad;
}

export const tests = {
	async 'accounts: the view is built in the runtime'(t) {
		const server = fakeServer();
		await open(t, server);
		const built = await t.page.evaluate(() => window.__aacLastAccounts?.builtBy || '');
		await t.check('the Accounts view comes from the runtime, not the page fallback', built === 'runtime');
	},
	async 'accounts: a save queued before sign-out is never sent with the next session'(t) {
		await t.newContext({ viewport: { width: 1440, height: 900 }, serviceWorkers: 'block' });
		await t.app.signIn();
		await serve(t, fakeServer());
		let signedIn = true;
		let epoch = 1;
		let release;
		const gate = new Promise((resolve) => { release = resolve; });
		const patches = [];
		const hidden = new Set();
		const json = (body, extra = {}) => ({ status: 200, contentType: 'application/json', body: JSON.stringify(body), ...extra });
		await t.page.route('**/api/auth/check', (r) => r.fulfill(json({ authenticated: signedIn, authRequired: true, configured: true, accessMode: 'login', username: 'reviewer', secureTransport: true, trustedLocalNetwork: true })));
		await t.page.route('**/api/auth/logout', (r) => { signedIn = false; return r.fulfill(json({ success: true })); });
		await t.page.route('**/api/auth/login', (r) => { signedIn = true; epoch = 2; return r.fulfill(json({ success: true, username: 'reviewer' }, { headers: { 'set-cookie': 'fixture_epoch=two; Path=/; SameSite=Lax' } })); });
		await t.page.route('**/api/accounts/dashboard?*', (r) => {
			const d = dashboard();
			d.settings.hiddenProviders = [...hidden];
			d.providers.forEach((p) => { p.visible = !hidden.has(p.id); });
			d.accounts.forEach((a) => { a.hidden = hidden.has(a.provider); });
			return r.fulfill(json(d));
		});
		await t.page.route('**/api/accounts/visibility', async (r) => {
			const body = r.request().postDataJSON();
			const cookie = await r.request().headerValue('cookie');
			patches.push({ epoch, body, nextSession: /fixture_epoch=two/.test(cookie || '') });
			for (const p of body.hiddenProviders?.hide || []) hidden.add(p);
			for (const p of body.hiddenProviders?.show || []) hidden.delete(p);
			const answer = { hiddenProviders: [...hidden], hiddenAccountIds: [], trayHiddenProviders: [], trayHiddenAccountIds: [] };
			if (patches.length === 1) await gate;
			await r.fulfill(json(answer)).catch(() => {});
		});
		try {
			await t.goto('/app/accounts?e2e', { settleMs: 300 });
			await t.page.waitForSelector('[data-probe="show:codex"]');
			await t.page.evaluate(() => { window.__oldController = window.aacFrameDashboard; });
			await t.page.click('[data-probe="tray:claude"]');
			await t.page.click('[data-probe="show:codex"]');
			await t.equal('only the first save has reached the server', patches.length, 1);
			await t.page.click('.chrome .select-btn[aria-label="Account"]');
			await t.page.locator('.acct-menu .menu-item', { hasText: 'Sign out' }).click();
			await t.page.waitForSelector('.signin-card');
			await t.page.fill('input[name="username"]', 'reviewer');
			await t.page.fill('input[name="password"]', 'Fixture-password-2026!');
			await t.page.click('.signin-card button[type="submit"]');
			await t.page.waitForSelector('[data-probe="show:codex"]');
			await t.check('the old controller stopped; a new one owns the page', await t.page.evaluate(() => window.__oldController.state().stopped && window.__oldController.id !== window.aacFrameDashboard.id));
			await t.page.click('[data-probe="show:codex"]');
			await t.until('the new session hides Codex', () => document.querySelector('[data-probe="show:codex"]')?.getAttribute('aria-checked') === 'false', null, { timeout: 5000, hard: true });
			await t.page.click('[data-probe="show:codex"]');
			await t.until('and shows it again', () => document.querySelector('[data-probe="show:codex"]')?.getAttribute('aria-checked') === 'true', null, { timeout: 5000, hard: true });
			const before = patches.length;
			release();
			await t.page.waitForTimeout(400);
			await t.page.click('.chrome button[aria-label="Refresh"]');
			await t.page.waitForTimeout(500);
			const shown = await t.page.evaluate(() => document.querySelector('[data-probe="show:codex"]')?.getAttribute('aria-checked'));
			await t.equal('the old queue sends no save after the new session has saved', patches.length, before, { note: JSON.stringify(patches.map((p) => ({ epoch: p.epoch, nextSession: p.nextSession, body: p.body }))) });
			await t.equal('the latest explicit Show choice stands', shown, 'true');
		} finally {
			release();
		}
		await t.app.provokedRequests([/\/api\/accounts\/visibility$/], 'the sign-out aborts the queued save');
	},

	async 'accounts: a sign-out just after Accounts lays out leaves no uncaught error'(t) {
		const server = fakeServer();
		await open(t, server);
		const errors = [];
		t.page.on('pageerror', (e) => errors.push(`pageerror: ${String(e?.message || e).slice(0, 200)}`));
		t.page.on('console', (m) => { if (m.type() === 'error' && /disposed|unreachable|panicked/i.test(m.text())) errors.push(`console: ${m.text().slice(0, 200)}`); });
		for (let round = 1; round <= 3; round++) {
			await t.page.click('.chrome .nav a[href="/app/home"]');
			await t.page.waitForTimeout(250);
			await t.page.evaluate(async () => {
				window.__kitFrame ||= window.requestAnimationFrame;
				const frame = window.__kitFrame.bind(window);
				window.requestAnimationFrame = (cb) => setTimeout(() => frame(cb), 400);
				document.querySelector('.chrome .nav a[href="/app/accounts"]').click();
				await new Promise((resolve) => setTimeout(resolve, 0));
				window.dispatchEvent(new CustomEvent('aac-dash', { detail: { key: 'signed-out', json: JSON.stringify({ state: 'default', reason: '' }) } }));
			});
			await t.page.waitForSelector('.signin-card', { timeout: 10000 });
			await t.page.waitForTimeout(900);
			await t.page.evaluate(() => { window.requestAnimationFrame = window.__kitFrame; });
			await t.page.evaluate(() => window.aacFrameSession.recheck());
			await t.until(`round ${round}: Accounts is drawn again`, () => document.querySelectorAll('.prov[data-provider]').length >= 9, null, { timeout: 30000, hard: true });
		}
		await t.page.waitForTimeout(500);
		await t.equal('no uncaught error from a callback of the page that went', errors, []);
		await t.app.provokedRequests([/\/api\/(accounts\/(preferences|registry|visibility)|app-updates\/status|auth\/(devices|network|session))(\?|$)/], "the sign-out aborts the page's reads in flight");
	},

	async 'accounts: every card is drawn natively, no Slint dashboard is loaded'(t) {
		const server = fakeServer();
		await open(t, server);
		await t.check('eleven provider cards and the settings cards', await t.page.evaluate(() =>
			document.querySelectorAll('.prov').length === 11 && !!document.querySelector('[data-probe="signin-card"]') && !!document.querySelector('[data-probe="update-card"]')));
		await t.check('no dashboard iframe, no bridge.js, no dashboard wasm', await t.page.evaluate(() => !document.querySelector('iframe.slint-frame') && !performance.getEntriesByType('resource').some((e) => /\/bridge\.js|ccs_account_dashboard/.test(e.name))));
		await t.check('Update apps spans the page above the columns', await t.page.evaluate(() => document.querySelector('.ac-page .ac-card')?.dataset.probe === 'update-card' && !!document.querySelector('.ac-top [data-probe="update-card"]')));
		await t.check('two columns at 1440', await t.page.evaluate(() => document.querySelectorAll('.ac-col').length === 2));
		await t.text(`${row('codex:one')} .acc-email`, 'codex.active@example.invalid');
		await t.check('the live Codex account carries no Active mark', await t.page.evaluate(() =>
			!document.querySelector('.acc-item[data-row="codex:one"] .active-mark, .acc-item[data-row="codex:one"].active')));
		await t.check('no account offers Activate any more', await t.page.evaluate(() => !document.querySelector('[data-probe^="activate:"]') && !document.querySelector('.active-mark')));
		await t.audit('accounts 1440');
	},

	async 'accounts: Codex device-code sign-in, from the name to Done'(t) {
		const server = fakeServer();
		await open(t, server);
		await t.page.click('[data-probe="add:codex"]');
		await t.page.waitForSelector('.prov[data-provider="codex"] .flow .field-input');
		await t.page.fill('.prov[data-provider="codex"] .flow .field-input', 'codex-3');
		await t.page.click('.prov[data-provider="codex"] .flow [data-probe="flow-submit:codex"]');
		await t.until('the code and the verification page show', () => document.querySelector('.prov[data-provider="codex"] .cb-text')?.textContent === 'ABCD-12345', null, { timeout: 15000 });
		await t.text('.prov[data-provider="codex"] .cb-url', 'https://auth.openai.com/codex/device');
		await t.visible('.prov[data-provider="codex"] [data-probe="flow-open-url:codex"]', 'Open verification page');
		await t.visible('.prov[data-provider="codex"] [data-probe="flow-copy:codex"]', 'Copy code');
		await t.page.context().route((u) => String(u).startsWith('https://auth.openai.com/'), (r) => r.fulfill({ status: 200, contentType: 'text/html', body: '<title>verification</title>' }));
		const popup = t.page.waitForEvent('popup', { timeout: 10000 });
		await t.page.click('.prov[data-provider="codex"] [data-probe="flow-open-url:codex"]');
		const opened = await popup;
		await t.equal('Open verification page opens it from the tap', new URL(opened.url()).origin, 'https://auth.openai.com');
		await opened.close();
		await t.page.click('.prov[data-provider="codex"] [data-probe="flow-copy:codex"]');
		await t.until('Copy code says what happened', () => [...document.querySelectorAll('.toast')].some((el) => /Code copied|Copy the code by hand/.test(el.textContent)), null, { timeout: 5000 });
		await t.until('the sign-in finishes', () => /is signed in as new\.codex@example\.invalid/.test(document.querySelector('.prov[data-provider="codex"] .flow-done')?.textContent || ''), null, { timeout: 15000 });
		const adds = changes(server).filter((r) => r.path === '/api/accounts/add');
		await t.equal('one add request with the typed profile name', JSON.stringify(adds.map((r) => sortedBody(r.body))), JSON.stringify([sortedBody({ provider: 'codex', profileName: 'codex-3' })]));
		await t.page.click('.prov[data-provider="codex"] [data-probe="flow-done:codex"]');
		await t.until('Done closes the panel', () => !document.querySelector('.prov[data-provider="codex"] .flow'));
	},

	async 'accounts: Cancel shows what the dashboard answers about the sign-in tool'(t) {
		const server = fakeServer({ cancelAnswer: { state: 'failed', error: { code: 'still_running' } } });
		const flow = '.prov[data-provider="codex"] .flow';
		await open(t, server);
		const startAndCancel = async () => {
			await t.page.click('[data-probe="add:codex"]');
			await t.page.fill(`${flow} .field-input`, 'codex-3');
			await t.page.click(`${flow} [data-probe="flow-submit:codex"]`);
			await t.until('the code shows', () => document.querySelector('.prov[data-provider="codex"] .cb-text')?.textContent === 'ABCD-12345', null, { timeout: 15000, hard: true });
			await t.page.click(`${flow} [data-probe="flow-cancel:codex"]`);
		};
		await startAndCancel();
		await t.until('a tool that did not stop is named in the open panel', () => /did not finish[^]*The sign-in tool is still running or being stopped/.test(document.querySelector('.prov[data-provider="codex"] .flow')?.textContent || ''), null, { timeout: 5000 });
		await t.equal('no message says it was cancelled', await t.page.$$eval('.toast', (els) => els.filter((el) => /Sign-in cancelled/.test(el.textContent)).length), 0);
		await t.page.click(`${flow} [data-probe="flow-cancel:codex"]`);
		await t.until('Close closes the panel', () => !document.querySelector('.prov[data-provider="codex"] .flow'), null, { timeout: 5000, hard: true });
		server.s.cancelAnswer = { state: 'cancelled' };
		await startAndCancel();
		await t.until('a confirmed cancel closes the panel and says so', () => !document.querySelector('.prov[data-provider="codex"] .flow') && [...document.querySelectorAll('.toast')].some((el) => /Sign-in cancelled/.test(el.textContent)), null, { timeout: 5000 });
		await t.equal('one cancel request each time', changes(server).filter((r) => /\/cancel$/.test(r.path)).length, 2);
	},

	async 'accounts: an API key is sent once and leaves the field at once'(t) {
		const server = fakeServer();
		await open(t, server);
		await t.page.click('[data-probe="add-key:kimi-code"]');
		const key = '.prov[data-provider="kimi-code"] .flow input[type="password"]';
		await t.page.waitForSelector(key);
		await t.page.fill(key, 'sk-test-not-a-real-key-7c2e');
		await t.page.fill('.prov[data-provider="kimi-code"] .flow .label-field input', 'Work');
		await t.page.click('.prov[data-provider="kimi-code"] [data-probe="flow-submit:kimi-code"]');
		await t.equal('the field is empty right after the submit', await t.page.evaluate((sel) => document.querySelector(sel)?.value ?? '', key), '');
		await t.until('the key is stored', () => /Key stored, ending in 7c2e/.test(document.querySelector('.prov[data-provider="kimi-code"] .flow-done')?.textContent || ''), null, { timeout: 15000 });
		const adds = changes(server).filter((r) => r.path === '/api/accounts/add');
		await t.equal('one add request with the key and its label', JSON.stringify(adds.map((r) => sortedBody(r.body))), JSON.stringify([sortedBody({ provider: 'kimi-code', key: 'sk-test-not-a-real-key-7c2e', label: 'Work' })]));
		await t.check('the key is nowhere on the page', await t.page.evaluate(() => !document.body.innerHTML.includes('sk-test-not-a-real-key')));
	},

	async 'accounts: a pasted code goes once and the field clears; a running job opens again after a reload'(t) {
		const job = { id: 'job_bbbbbbbbbbbbbbbb', provider: 'antigravity', kind: 'supervised-cli', mode: 'add', state: 'awaiting_code', profileName: 'agy-2', verification: { url: 'https://accounts.google.com/o/oauth2/auth', userCode: null, expiresAt: null } };
		const server = fakeServer({ runningJobs: [job] });
		server.s.jobs.set(job.id, [job]);
		await open(t, server);
		const field = '.prov[data-provider="antigravity"] .flow .field-input';
		await t.until('the running job opened its flow on load', () => !!document.querySelector('.prov[data-provider="antigravity"] .flow .field-input'), null, { timeout: 15000 });
		await t.page.fill(field, '4/0AbCdEf-test-code');
		await t.page.click('.prov[data-provider="antigravity"] [data-probe="flow-submit:antigravity"]');
		await t.equal('the code field is empty right after the submit', await t.page.evaluate((sel) => document.querySelector(sel)?.value ?? '', field), '');
		await t.until('it waits for the dashboard to save it', () => /Saving the sign-in/.test(document.querySelector('.prov[data-provider="antigravity"] .flow-wait')?.textContent || ''), null, { timeout: 15000 });
		const codes = changes(server).filter((r) => r.path.endsWith('/code'));
		await t.equal('one code request', JSON.stringify(codes.map((r) => r.body)), JSON.stringify([{ code: '4/0AbCdEf-test-code' }]));
	},

	async 'accounts: remove asks first, then sends its one-use token once'(t) {
		const server = fakeServer();
		await open(t, server);
		await t.page.click(`${row('codex:two')} [data-probe="remove:codex:two"]`);
		await t.until('the confirmation line names the effect', () => /Its saved Codex login is deleted\./.test(document.querySelector('.acc-item[data-row="codex:two"] .row-line.confirm')?.textContent || ''), null, { timeout: 10000 });
		await t.check('nothing is removed yet', !server.s.removed.has('codex:two'));
		await t.page.click(`${row('codex:two')} [data-probe="remove-commit:codex:two"]`);
		await t.until('the row goes', () => !document.querySelector('.acc-item[data-row="codex:two"]'), null, { timeout: 15000 });
		const removes = changes(server).filter((r) => r.path === '/api/accounts/codex%3Atwo/remove');
		await t.equal('an ask, then one commit with the token', JSON.stringify(removes.map((r) => r.body)), JSON.stringify([{}, { confirmationToken: 'tok-remove-codex:two' }]));
	},

	async 'accounts: restore from the trash asks first, then sends its token once'(t) {
		const server = fakeServer();
		await open(t, server);
		await t.page.click('[data-probe="restore:tr_0123456789abcdef"]');
		await t.until('the restore line names the effect', () => /moves back on Mac and Windows/.test(document.querySelector('.trash .row-line.confirm')?.textContent || ''), null, { timeout: 10000 });
		await t.page.click('[data-probe="restore-commit:tr_0123456789abcdef"]');
		await t.until('the trash row goes', () => !document.querySelector('.trash-head'), null, { timeout: 15000 });
		const restores = changes(server).filter((r) => r.path.endsWith('/restore'));
		await t.equal('an ask, then one commit with the token', JSON.stringify(restores.map((r) => r.body)), JSON.stringify([{}, { confirmationToken: 'tok-restore' }]));
	},

	async 'accounts: the live Codex login signs in again in place'(t) {
		const server = fakeServer();
		await open(t, server);
		const again = `${row('codex:one')} [data-probe="signin-again:codex:one"]`;
		await t.equal('Sign in again is enabled on the live row', await t.page.$eval(again, (el) => !el.disabled && el.getAttribute('aria-disabled') !== 'true'), true);
		await t.page.click(again);
		await t.until('the device code shows', () => document.querySelector('.prov[data-provider="codex"] .cb-text')?.textContent === 'WXYZ-67890', null, { timeout: 15000 });
		await t.equal('one sign-in request for the live row', JSON.stringify(changes(server).map((r) => r.path)), JSON.stringify(['/api/accounts/codex%3Aone/signin-again']));
		await t.equal('no refusal line', await t.page.$$eval(`${row('codex:one')} .row-line.refuse`, (els) => els.length), 0);
	},

	'accounts: a Codex login read from T3 signs in again at 1600': (t) => step3SignInAgain(t, { width: 1600, height: 900 }),
	'accounts: a Codex login read from T3 signs in again on a phone at 393': (t) => step3SignInAgain(t, { width: 393, height: 852, phone: true }),

	'accounts: an Antigravity login on another computer signs in again at 1600': (t) => antigravitySignInElsewhere(t, { width: 1600, height: 900 }),
	'accounts: an Antigravity login on another computer signs in again on a phone at 393': (t) => antigravitySignInElsewhere(t, { width: 393, height: 852, phone: true }),
	'accounts: an Antigravity sign-in that leaves agy behind still succeeds at 1600': (t) => antigravitySignInWithARemark(t, { width: 1600, height: 900 }, ANTIGRAVITY_REMARKS[0]),
	'accounts: an Antigravity sign-in that leaves agy behind still succeeds on a phone at 393': (t) => antigravitySignInWithARemark(t, { width: 393, height: 852, phone: true }, ANTIGRAVITY_REMARKS[0]),
	'accounts: an Antigravity sign-in beside another tool\'s login still succeeds at 1600': (t) => antigravitySignInWithARemark(t, { width: 1600, height: 900 }, ANTIGRAVITY_REMARKS[1]),
	'accounts: an Antigravity sign-in beside another tool\'s login still succeeds on a phone at 393': (t) => antigravitySignInWithARemark(t, { width: 393, height: 852, phone: true }, ANTIGRAVITY_REMARKS[1]),

	async 'accounts: the live Antigravity login signs in again in place'(t) {
		const server = fakeServer({ rich: true });
		await open(t, server);
		const again = `${row('antigravity:a1')} [data-probe="signin-again:antigravity:a1"]`;
		await t.equal('Sign in again is enabled on the live row', await t.page.$eval(again, (el) => !el.disabled && el.getAttribute('aria-disabled') !== 'true'), true);
		await t.page.click(again);
		await t.until('the Google sign-in page shows', () => document.querySelector('.prov[data-provider="antigravity"] .cb-url')?.textContent === 'https://accounts.google.com/o/oauth2/auth?fixture=a1', null, { timeout: 15000 });
		await t.equal('one sign-in request for the live row', JSON.stringify(changes(server).map((r) => r.path)), JSON.stringify(['/api/accounts/antigravity%3Aa1/signin-again']));
		await t.equal('no refusal line', await t.page.$$eval(`${row('antigravity:a1')} .row-line.refuse`, (els) => els.length), 0);
	},

	async 'accounts: a newly live Antigravity login keeps its renewal tip while the registry catches up'(t) {
		const server = fakeServer({ rich: true });
		const id = 'antigravity:profile:a1';
		let live = false;
		let hold = null;
		let registryReads = 0;
		const json = (body) => ({ status: 200, contentType: 'application/json', body: JSON.stringify(body) });
		const board = () => {
			const d = dashboard({ rich: true });
			const a = d.accounts.find((x) => x.id === 'antigravity:a1');
			Object.assign(a, { id, isActive: false, platform: 'ubuntu', capabilities: { antigravityProfileId: 'a1' } });
			return d;
		};
		await t.newContext({ viewport: { width: 1440, height: 900 }, serviceWorkers: 'block' });
		await t.app.signIn();
		await serve(t, server);
		await t.page.route((u) => new URL(u).pathname === '/api/accounts/dashboard', (r) => r.fulfill(json(board())));
		await t.page.route((u) => new URL(u).pathname === '/api/antigravity/profiles', (r) => r.fulfill(json({ schemaVersion: 1, hostId: 'ubuntu',
			profiles: [{ id: 'a1', email: 'agy.workspace@example.invalid', plan: 'pro', hostId: 'ubuntu', available: true, selected: live }] })));
		await t.page.route((u) => new URL(u).pathname === '/api/accounts/registry', async (r) => {
			registryReads++;
			const refused = live;
			if (hold) await hold;
			const accounts = board().accounts.map((a) => ({ id: a.id, provider: a.provider, actions: { remove: true, signInAgain: true, replaceKey: true, recheck: true },
				removeRefusal: a.id === 'codex:one' || (a.id === id && refused) ? 'account_active' : null }));
			await r.fulfill(json({ providers: [], accounts, jobs: [], trash: [] })).catch(() => {});
		});
		await t.goto('/app/accounts?e2e', { settleMs: 300 });
		const again = `${row(id)} [data-probe="signin-again:${id}"]`;
		const tip = () => t.page.$eval(again, (el) => el.closest('[title]')?.getAttribute('title') || '').catch(() => '');
		await t.until('the saved Antigravity profile is drawn with its Sign in again', (sel) => !!document.querySelector(sel), again, { timeout: 45000, hard: true });
		await t.until('a saved, not live, profile is told which computer renews its login', (sel) => /Sign in again on Ubuntu; the Antigravity login there is renewed, /.test(document.querySelector(sel)?.closest('[title]')?.getAttribute('title') || ''), again, { timeout: 15000 });
		let release;
		hold = new Promise((resolve) => { release = resolve; });
		live = true;
		const reads = registryReads;
		await t.page.evaluate(() => window.aacFrameDashboard.accountsChanged());
		const deadline = Date.now() + 15000;
		while (registryReads === reads && Date.now() < deadline) await t.page.waitForTimeout(100);
		await t.check('the registry was asked again after the new dashboard and inventory', registryReads > reads);
		await t.check('while the registry is held, the newly live login says signing in renews the live login', /live Antigravity login there is renewed too/.test(await tip()), await tip());
		await t.check('its Remove is not refused yet (the registry has not said so)', await t.page.$$eval(`${row(id)} .row-line.refuse`, (els) => els.length) === 0);
		release();
		hold = null;
		await t.page.click(`${row(id)} [data-probe="remove:${id}"]`);
		await t.until('once the registry lands, Remove is refused for the live login', (sel) => /live login/.test(document.querySelector(sel)?.textContent || ''), `${row(id)} .row-line.refuse`, { timeout: 15000 });
		await t.check('and Sign in again still says it renews the live login', /live Antigravity login there is renewed too/.test(await tip()), await tip());
		await t.equal('no change was sent', changes(server).length, 0);
	},

	async 'accounts: a long name stays on one line with its pencil right after it on a phone'(t) {
		const server = fakeServer({ rich: true });
		await open(t, server, { width: 402, height: 874, phone: true });
		const nameLine = await t.page.evaluate((r) => {
			const name = document.querySelector(`${r} .acc-email`);
			const pen = document.querySelector(`${r} [data-probe^="rename:"]`);
			if (!name || !pen) return null;
			const a = name.getBoundingClientRect();
			const b = pen.getBoundingClientRect();
			const lh = parseFloat(getComputedStyle(name).lineHeight) || 18;
			return { height: a.height, lh, gap: b.left - a.right, title: name.getAttribute('title') };
		}, row('claude:three'));
		await t.check('a long name stays on one line beside its pencil', !!nameLine && nameLine.height < nameLine.lh * 1.5, JSON.stringify(nameLine));
		await t.check('the pencil sits right after the name', !!nameLine && nameLine.gap >= -1 && nameLine.gap <= 8, JSON.stringify(nameLine));
		await t.equal('the full name is the title of a name cut short', nameLine?.title, 'third-claude-with-a-long-name@example.invalid');
		await t.crop('accounts-long-name-pencil-phone-402', '.prov[data-provider="claude"]', 'phone 402: Claude rows, each name on one line with its pencil right after it');
		await t.equal('no request was sent', changes(server).length, 0);
	},

	async 'accounts: renaming an account sends only the new name and keeps the page on screen'(t) {
		const server = fakeServer();
		await open(t, server, { width: 402, height: 874, phone: true });
		const sel = {
			row: row('codex:two'),
			pencil: `${row('codex:two')} [data-probe="rename:codex:two"]`,
			input: `${row('codex:two')} [data-probe="rename-input:codex:two"]`,
			error: `${row('codex:two')} .acc-rename-err`,
			refusal: `${row('codex:two')} .row-line.refuse`,
			name: `${row('codex:two')} .acc-email`,
			sub: `${row('codex:two')} .acc-sub-email`,
		};
		const pencil = async (why) => {
			try {
				await t.page.click(sel.pencil, { timeout: 5000 });
			} catch (error) {
				const state = await t.page.evaluate((s) => document.querySelector(s.row)?.outerHTML.slice(0, 1500) || 'no row', sel);
				throw new Error(`the pencil could not be pressed (${why}): ${error.message.split('\n')[0]} | row: ${state}`);
			}
			await t.page.waitForSelector(sel.input, { timeout: 5000 });
		};
		await t.check('the pencil sits on the name line, not on a line of its own', await t.page.evaluate((s) => {
			const button = document.querySelector(s.pencil)?.getBoundingClientRect();
			const name = document.querySelector(`${s.row} .acc-email`)?.getBoundingClientRect();
			return !!button && !!name && button.top < name.bottom && button.bottom > name.top;
		}, sel));
		await pencil('first open');
		const field = await t.page.evaluate((s) => {
			const el = document.querySelector(s.input);
			return el ? { size: parseFloat(getComputedStyle(el).fontSize), height: el.getBoundingClientRect().height } : null;
		}, sel);
		await t.check('the rename field is 16px on a touch screen, so iOS never zooms', !!field && field.size >= 16, JSON.stringify(field));
		await t.check('and the field stays a single line a finger can hit', !!field && field.height >= 34 && field.height <= 40, JSON.stringify(field));
		await t.snap('accounts-rename-open-402x874');
		await t.page.fill(sel.input, '   ');
		await t.page.keyboard.press('Enter');
		await t.until('the inline refusal', (s) => document.querySelector(s.error)?.textContent === 'Name the account first.', sel, { timeout: 5000 });
		await t.equal('no request was sent', changes(server).length, 0);
		await t.check('Enter in the field never opens the row\'s Details', await t.page.evaluate((s) => !document.querySelector('.details') && !document.querySelector(s.row)?.classList.contains('sel'), sel));
		await t.page.fill(sel.input, 'Second account');
		await t.page.keyboard.press('Escape');
		await t.until('Escape closes the field', (s) => !document.querySelector(s.input) && !!document.querySelector(s.pencil), sel, { timeout: 5000 });
		await t.equal('still no request was sent', changes(server).length, 0);
		await pencil('after Escape');
		await t.page.fill(sel.input, 'Busy name');
		await t.page.keyboard.press('Enter');
		await t.until('the server refusal under the row', (s) => /Another change to these saved logins is running/.test(document.querySelector(s.refusal)?.textContent || ''), sel, { timeout: 10000 });
		await pencil('after the server refusal');
		await t.page.fill(sel.input, 'Second account');
		await t.page.keyboard.press('Enter');
		await t.until('the rename toast', () => [...document.querySelectorAll('.toast')].some((el) => /Renamed to Second account/.test(el.textContent)), null, { timeout: 10000 });
		const patches = changes(server);
		await t.equal('the refused name, then the new name, each sent once', JSON.stringify(patches.map((r) => [r.method, r.path, r.body.label])), JSON.stringify([['PATCH', '/api/accounts/codex%3Atwo', 'Busy name'], ['PATCH', '/api/accounts/codex%3Atwo', 'Second account']]));
		await t.until('the field closes and the new name is the heading', (s) => !document.querySelector(s.input) && document.querySelector(s.name)?.textContent === 'Second account', sel, { timeout: 15000 });
		await t.equal('the email is the line under the name', await t.page.$eval(sel.sub, (el) => el.textContent).catch(() => ''), 'codex.second@example.invalid');
		await t.check('the refusal line is gone after the save', await t.page.evaluate((s) => !document.querySelector(s.refusal), sel));
		await t.noConsoleErrors('only the injected rename refusal reached the console', {
			allow: [/^Failed to load resource: the server responded with a status of 409 \(Conflict\) http:\/\/127\.0\.0\.1:\d+\/api\/accounts\/codex%3Atwo$/],
		});
		await t.snap('accounts-rename-saved-402x874');
		await t.check('the phone page never scrolls sideways', await t.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1), await t.page.evaluate(() => `${document.documentElement.scrollWidth} vs ${innerWidth}`));
		await t.app.provokedRequests([/\/api\/accounts\/codex%3Atwo$/], 'the stubbed rename conflict (409)');
	},

	async 'accounts: a name is the heading over its email, and a key without one takes an email beside its name'(t) {
		const key = {
			id: 'opencode-go:acct:0123abcd', provider: 'opencode-go', providerLabel: 'OpenCode Go', label: 'Account 2', email: null,
			plan: 'go', platform: 'ubuntu', host: 'ubuntu', source: 'fixture', status: 'ok', message: null,
			fetchedAt: new Date().toISOString(), sampledAt: new Date().toISOString(), isActive: false, hidden: false, trayHidden: false,
			windows: [{ key: 'monthly', label: 'Monthly usage', usedPercent: 5, remainingPercent: 95, resetAt: new Date(Date.now() + 864e5 * 9).toISOString(), windowMinutes: 43200 }],
			capabilities: {}, signInNeeded: [],
		};
		const server = fakeServer({ extra: [key] });
		await open(t, server, { width: 402, height: 874, phone: true });
		const id = key.id;
		const sel = {
			row: row(id),
			pencil: `${row(id)} [data-probe="rename:${id}"]`,
			name: `${row(id)} [data-probe="rename-input:${id}"]`,
			email: `${row(id)} [data-probe="rename-email:${id}"]`,
			error: `${row(id)} .acc-rename-err`,
			heading: `${row(id)} .acc-email`,
			sub: `${row(id)} .acc-sub-email`,
		};
		await t.until('the OpenCode Go key row is drawn', (s) => !!document.querySelector(s.pencil), sel, { timeout: 30000, hard: true });
		await t.equal('with no email yet, its name is the heading and there is no email line', await t.page.evaluate((s) => [document.querySelector(s.heading)?.textContent, !!document.querySelector(s.sub)], sel), ['Account 2', false]);
		await t.page.click(sel.pencil);
		await t.page.waitForSelector(sel.email, { timeout: 5000 });
		const fields = await t.page.evaluate((s) => [s.name, s.email].map((q) => {
			const el = document.querySelector(q);
			const r = el?.getBoundingClientRect();
			return el ? { size: parseFloat(getComputedStyle(el).fontSize), top: Math.round(r.top), right: Math.round(r.right), type: el.type } : null;
		}), sel);
		await t.check('the Name and Email fields are 16px on a touch screen, so iOS never zooms', fields.every((f) => f && f.size >= 16), JSON.stringify(fields));
		await t.check('the email field is a real email input under the name field', fields[1]?.type === 'email' && fields[1].top > fields[0].top, JSON.stringify(fields));
		await t.check('both fields stay inside the phone width', fields.every((f) => f && f.right <= 402), JSON.stringify(fields));
		await t.snap('name-heading-email-open-402x874');
		await t.page.fill(sel.email, 'not-an-email');
		await t.page.keyboard.press('Enter');
		await t.until('the inline email refusal', (s) => document.querySelector(s.error)?.textContent === 'That email does not look like name@example.com.', sel, { timeout: 5000 });
		await t.equal('no request was sent', changes(server).length, 0);
		await t.check('Enter in the email field never opens the row\'s Details', await t.page.evaluate((s) => !document.querySelector('.details') && !document.querySelector(s.row)?.classList.contains('sel'), sel));
		await t.page.fill(sel.email, 'go.key@example.invalid');
		await t.page.keyboard.press('Enter');
		await t.until('the email toast', () => [...document.querySelectorAll('.toast')].some((el) => /Email saved for Account 2/.test(el.textContent)), null, { timeout: 10000 });
		await t.equal('one PATCH with the name and the email', JSON.stringify(changes(server).map((r) => [r.method, r.path, sortedBody(r.body)])), JSON.stringify([['PATCH', '/api/accounts/opencode-go%3Aacct%3A0123abcd', sortedBody({ label: 'Account 2', email: 'go.key@example.invalid' })]]));
		await t.until('the email shows under the name', (s) => document.querySelector(s.sub)?.textContent === 'go.key@example.invalid', sel, { timeout: 15000 });
		const lines = await t.page.evaluate((s) => [s.heading, s.sub].map((q) => {
			const el = document.querySelector(q);
			const lh = parseFloat(getComputedStyle(el).lineHeight) || 18;
			return { text: el.textContent, oneLine: el.getBoundingClientRect().height < lh * 1.5, top: Math.round(el.getBoundingClientRect().top) };
		}), sel);
		await t.check('name and email each take one line, the email under the name', lines.every((l) => l.oneLine) && lines[1].top > lines[0].top, JSON.stringify(lines));
		await t.page.evaluate((s) => document.querySelector(s.row)?.scrollIntoView({ block: 'center' }), sel);
		await t.snap('name-heading-opencode-key-402x874');
		const claudeRow = row('claude:one');
		await t.page.click(`${claudeRow} [data-probe="rename:claude:one"]`);
		await t.page.waitForSelector(`${claudeRow} [data-probe="rename-input:claude:one"]`, { timeout: 5000 });
		await t.equal('a Claude row offers no email field', await t.page.$$eval(`${claudeRow} [data-probe^="rename-email:"]`, (els) => els.length), 0);
		await t.page.fill(`${claudeRow} [data-probe="rename-input:claude:one"]`, 'Work Claude');
		await t.page.keyboard.press('Enter');
		await t.until('the renamed Claude row is headed by its name over its email', () => document.querySelector('.acc-item[data-row="claude:one"] .acc-email')?.textContent === 'Work Claude'
			&& document.querySelector('.acc-item[data-row="claude:one"] .acc-sub-email')?.textContent === 'one.claude@example.invalid', null, { timeout: 15000 });
		await t.equal('the Claude rename sent the name alone', JSON.stringify(changes(server).at(-1)?.body), JSON.stringify({ label: 'Work Claude' }));
		await t.check('the phone page never scrolls sideways', await t.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1));
		await t.page.evaluate(() => document.querySelector('.acc-item[data-row="claude:one"]')?.scrollIntoView({ block: 'center' }));
		await t.page.waitForTimeout(300);
		await t.snap('name-heading-claude-renamed-402x874');
		await t.noConsoleErrors('the page logged no errors');
	},

	async 'accounts: desktop density at the owner\'s widths: facts never squeezed, readable rename fields, tray marks clear of their names'(t) {
		const key = {
			id: 'opencode-go:acct:0123abcd', provider: 'opencode-go', providerLabel: 'OpenCode Go', label: 'Account 2', email: null,
			plan: 'go', platform: 'ubuntu', host: 'ubuntu', source: 'fixture', status: 'ok', message: null,
			fetchedAt: new Date().toISOString(), sampledAt: new Date().toISOString(), isActive: false, hidden: false, trayHidden: false,
			windows: [{ key: 'monthly', label: 'Monthly usage', usedPercent: 5, remainingPercent: 95, resetAt: new Date(Date.now() + 864e5 * 9).toISOString(), windowMinutes: 43200 }],
			capabilities: {}, signInNeeded: [],
		};
		for (const [width, cols] of [[1440, 2], [1760, 3], [1955, 3]]) {
			const server = fakeServer({ rich: true, extra: [key] });
			await open(t, server, { width, height: 1100 });
			await t.until(`${width}: the OpenCode Go key row is drawn`, (id) => !!document.querySelector(`.acc-item[data-row="${id}"]`), key.id, { timeout: 30000, hard: true });
			const page = await t.page.evaluate(() => {
				const cards = [...document.querySelectorAll('.ac-col .ac-card')].map((c) => Math.round(c.getBoundingClientRect().width));
				const rows = [...document.querySelectorAll('.prov .acc-row')].map((row) => {
					const cs = getComputedStyle(row);
					const inner = row.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight);
					const info = row.querySelector('.acc-info');
					const r = info.getBoundingClientRect();
					const lh = parseFloat(getComputedStyle(info).lineHeight) || 18;
					return { id: row.closest('.acc-item')?.dataset.row, inner: Math.round(inner), info: Math.round(r.width), lines: Math.round(r.height / lh), pad: parseFloat(cs.paddingLeft) };
				});
				const names = [...document.querySelectorAll('.prov .acc-name-line .acc-email')].map((el) => ({ text: el.textContent, h: el.getBoundingClientRect().height, lh: parseFloat(getComputedStyle(el).lineHeight) || 19 }));
				return { cols: document.querySelectorAll('.ac-col').length, cards, rows, names, sideways: document.documentElement.scrollWidth > innerWidth + 1 };
			});
			await t.equal(`${width}: ${cols} columns`, page.cols, cols);
			await t.check(`${width}: every card in the columns is at least 480 px wide`, page.cards.every((w) => w >= 480), JSON.stringify(page.cards));
			const squeezed = page.rows.filter((r) => r.info > 0 && r.info < r.inner * 0.5);
			await t.check(`${width}: no row's facts are squeezed into less than half of its width`, squeezed.length === 0, JSON.stringify(squeezed));
			const tall = page.rows.filter((r) => r.lines > 2);
			await t.check(`${width}: every row's facts fit in two lines`, tall.length === 0, JSON.stringify(tall));
			await t.check(`${width}: rows breathe like the plates on Home (20 px sides)`, page.rows.every((r) => r.pad >= 19), JSON.stringify(page.rows.map((r) => r.pad)));
			const broken = page.names.filter((n) => n.h > n.lh * 1.5);
			await t.check(`${width}: every account name is one line`, broken.length === 0, JSON.stringify(broken));
			await t.check(`${width}: no sideways scroll`, !page.sideways);
			const sel = { row: row(key.id), pencil: `${row(key.id)} [data-probe="rename:${key.id}"]`, name: `${row(key.id)} [data-probe="rename-input:${key.id}"]`, email: `${row(key.id)} [data-probe="rename-email:${key.id}"]`,
				save: `${row(key.id)} [data-probe="rename-save:${key.id}"]`, cancel: `${row(key.id)} [data-probe="rename-cancel:${key.id}"]` };
			await t.page.click(sel.pencil);
			await t.page.waitForSelector(sel.email, { timeout: 5000 });
			const f = await t.page.evaluate((s) => {
				const box = (q) => { const el = document.querySelector(q); const r = el.getBoundingClientRect(); return { w: Math.round(r.width), h: Math.round(r.height), top: Math.round(r.top), left: Math.round(r.left), right: Math.round(r.right), size: parseFloat(getComputedStyle(el).fontSize) }; };
				const card = document.querySelector(s.row).closest('.ac-card').getBoundingClientRect();
				return { name: box(s.name), email: box(s.email), save: box(s.save), cancel: box(s.cancel), card: { left: Math.round(card.left), right: Math.round(card.right) } };
			}, sel);
			await t.check(`${width}: the Name field is readable (160 px or more, 13 px text, 30 px tall)`, f.name.w >= 160 && f.name.size >= 13 && f.name.h >= 30, JSON.stringify(f.name));
			await t.check(`${width}: the Email field shows its whole placeholder (200 px or more, 13 px text)`, f.email.w >= 200 && f.email.size >= 13 && f.email.h >= 30, JSON.stringify(f.email));
			await t.check(`${width}: Save and Cancel share one line`, f.save.top === f.cancel.top && f.cancel.left > f.save.right, JSON.stringify([f.save, f.cancel]));
			await t.check(`${width}: the fields stay inside their card`, [f.name, f.email, f.save, f.cancel].every((b) => b.left >= f.card.left && b.right <= f.card.right), JSON.stringify(f));
			if (width === 1955) await t.crop('density-opencode-rename-1955', '.prov[data-provider="opencode-go"]', 'The owner\'s width: OpenCode Go card with the rename open; facts on one or two lines beside the switches; Name and Email readable; Save and Cancel together');
			await t.page.keyboard.press('Escape');
			const marks = await t.page.evaluate(() => [...document.querySelectorAll('.devices .dv-row')].map((r) => {
				const g = r.querySelector('.glyph').getBoundingClientRect();
				const svg = r.querySelector('.glyph svg').getBoundingClientRect();
				const text = r.querySelector('.dv-text').getBoundingClientRect();
				return { gap: Math.round(text.left - Math.max(g.right, svg.right)), spill: Math.round(svg.width - g.width), w: Math.round(svg.width) };
			}));
			await t.check(`${width}: two paired trays listed`, marks.length === 2, JSON.stringify(marks));
			await t.check(`${width}: each tray's mark is drawn inside its box, 10 px or more from its name`, marks.every((m) => m.spill <= 0 && m.gap >= 10 && m.w >= 16), JSON.stringify(marks));
			if (width === 1955) await t.crop('density-paired-trays-1955', '[data-probe="signin-card"] .devices', 'paired tray apps: Apple and Windows marks with a clear gap before each name');
		}
	},

	async 'accounts: a refused control says why under its row and sends nothing'(t) {
		const server = fakeServer();
		await open(t, server);
		await t.page.click(`${row('codex:one')} [data-probe="remove:codex:one"]`);
		await t.until('the remove refusal', () => /is the live login on its computer, so it cannot be removed\./.test(document.querySelector('.acc-item[data-row="codex:one"] .row-line.refuse')?.textContent || ''), null, { timeout: 10000 });
		await t.equal('no switch-first advice', /another account/i.test(await t.page.$eval('.acc-item[data-row="codex:one"] .row-line.refuse', (el) => el.textContent || '')), false);
		await t.equal('no change was sent', changes(server).length, 0);
	},

	async 'accounts: Details opens from a row, swaps, and closes'(t) {
		const server = fakeServer();
		await open(t, server);
		await t.page.click(`${row('codex:two')} .acc-email`);
		await t.until('Details shows the account', () => document.querySelector('.details .dt-title')?.textContent === 'codex.second@example.invalid', null, { timeout: 10000 });
		await t.check('its row is selected', await t.page.evaluate(() => document.querySelector('.acc-item[data-row="codex:two"]').classList.contains('sel')));
		await t.check('its windows are listed', await t.page.evaluate(() => document.querySelectorAll('.details .dm').length >= 2));
		await t.page.click(`${row('claude:one')} .acc-email`);
		await t.until('a row click swaps it', () => document.querySelector('.details .dt-title')?.textContent === 'one.claude@example.invalid', null, { timeout: 10000 });
		await t.visible('.details .dt-acts button:has-text("Open on Mac")', 'Claude Details has Open on Mac');
		await t.page.keyboard.press('Escape');
		await t.until('Escape closes it', () => !document.querySelector('.details'), null, { timeout: 5000 });
		await t.page.click(`${row('claude:one')} .acc-email`);
		await t.page.waitForSelector('.details');
		await t.page.click('[data-probe="details-close"]');
		await t.until('the close button closes it', () => !document.querySelector('.details'), null, { timeout: 5000 });
	},

	async 'accounts: an Update apps row shows the diagnostic summary and hides raw installer output'(t) {
		const server = fakeServer({ update: updateJob() });
		await open(t, server);
		await t.until('the Update apps table is open', () => !!document.querySelector('[data-probe="update-card"] .upd-table'), null, { timeout: 15000, hard: true });
		const cell = await t.page.evaluate(() => {
			const item = [...document.querySelectorAll('.ut-item')].find((i) => i.querySelector('.ut-app')?.textContent.trim() === 'Antigravity CLI');
			const cells = item ? [...item.querySelectorAll('.ut-cell')] : [];
			const failed = cells.find((c) => c.innerText.trim() === 'installer failed');
			return failed ? { title: failed.getAttribute('title') || '', crit: failed.classList.contains('w-crit') } : null;
		});
		await t.check('the failed cell says "installer failed" in red, not just "failed"', !!cell && cell.crit);
		const summary = "Installer output isn't saved; cause: its installer failed, exit code 1";
		await t.check('its tip names the cause, tool, exit code and step times',
			!!cell && cell.title.includes('Cause: its installer failed · ran agy · checking 900ms, updating 4.2s · ' + summary));
		await t.check('its tip hides saved command text and raw output',
			!!cell && !cell.title.includes('agy update') && !cell.title.includes('Error: connection reset by peer'));
		await t.page.evaluate(() => [...document.querySelectorAll('.ut-item')].find((i) => i.querySelector('.ut-app')?.textContent.trim() === 'Antigravity CLI')?.querySelector('button.ut-row')?.click());
		await t.until('its details show the diagnostic summary for Nas1', (text) => [...document.querySelectorAll('.ut-details li')].some((li) => li.textContent.includes('Nas1') && li.textContent.includes(text)), summary, { timeout: 5000 });
		await t.check('its details hide saved command text and raw output', await t.page.$eval('.ut-details', (el) =>
			!el.textContent.includes('agy update') && !el.textContent.includes('Error: connection reset by peer')));
		await t.check('rows without diagnostics keep their old words', await t.page.evaluate(() => [...document.querySelectorAll('.ut-cell')].some((c) => c.innerText.trim() === 'quit to finish')));
	},

	async 'accounts: Retry failed reruns only the last run\'s failed rows'(t) {
		const job = updateJob();
		const counted = ['updated', 'current', 'failed'].map((status) => `, ${job.results.filter((r) => r.status === status).length} ${status}`).join('');
		const server = fakeServer({ update: job });
		await open(t, server);
		await t.until('the Update apps table is open', () => !!document.querySelector('[data-probe="update-card"] .upd-table'), null, { timeout: 15000, hard: true });
		const line = await t.page.evaluate(() => document.querySelector('[data-probe="update-card"] .uh-line')?.textContent || '');
		await t.check('the head counts updated, current and failed rows', line.includes(counted), `"${line}" does not say "${counted}"`);
		await t.check('Retry failed is offered for the failed row', await t.page.evaluate(() => {
			const button = document.querySelector('[data-probe="update-retry"]');
			return !!button && !button.disabled && button.textContent.trim() === 'Retry failed';
		}));
		await t.shot('update-retry-before', 'Update apps counts and Retry failed before the retry');
		await t.page.click('[data-probe="update-retry"]');
		await t.until('the retry job draws only the failed computer', () => {
			const hosts = [...document.querySelectorAll('[data-probe="update-card"] .ut-host .cap')].map((h) => h.textContent.trim());
			return hosts.length === 1 && hosts[0] === 'Nas1';
		}, null, { timeout: 15000 });
		await t.check('the retried row is updated and Retry failed is gone', await t.page.evaluate(() => {
			const cell = document.querySelector('[data-probe="update-card"] .ut-cell');
			return cell?.innerText.trim() === '→ 1.5.9' && !document.querySelector('[data-probe="update-retry"]');
		}));
		await t.check('the page sent the retry action', changes(server).some((r) => r.path === '/api/app-updates/retry'));
		await t.shot('update-retry-after', 'After Retry failed: only Nas1 and Antigravity CLI, no retry offered');
	},

	async 'accounts: Update apps on a phone: no head overlap, no word broken, every state shown'(t) {
		const sizes = [[375, 812, true, false, 'small phone'], [390, 844, true, false, 'phone'], [402, 874, true, false, 'phone'], [466, 678, true, true, 'folded Duo'], [669, 869, true, false, 'open Duo'], [760, 900, false, false, 'window']];
		const job = updateJob({ restartFailed: true, contract: true });
		const apps = appsOf(job);
		const words = updateWords(job);
		const restartRow = job.results.find((r) => r.status === 'restart_failed' && !/not registered yet/.test(r.message));
		const measure = () => t.page.evaluate(measureUpdateTable, words);
		const appRow = (m, app) => m?.rows.find((r) => r.app === app);
		const toggle = (app) => t.page.evaluate((app) => [...document.querySelectorAll('.ut-item')].find((i) => i.querySelector('.ut-app')?.textContent.trim() === app)?.querySelector('button.ut-row')?.click(), app);
		for (const [width, height, phone, duo, what] of sizes) {
			const at = `${width} px`;
			await open(t, fakeServer({ update: job }), { width, height, phone, duo });
			await t.page.click('[data-probe="update-card"] .upd-head');
			await t.until(`${at}: the Update apps table opens`, () => !!document.querySelector('[data-probe="update-card"] .upd-table'), null, { timeout: 10000, hard: true });
			await t.until(`${at}: the card has stopped moving`, () => document.querySelector('[data-probe="update-card"]').getAnimations({ subtree: true }).every((a) => a.playState !== 'running'), null, { timeout: 5000 });
			await t.page.evaluate(() => document.fonts.ready);
			const m = await measure();
			await t.check(`${at}: seven computers are too many for full words here, so the table is compact`, m?.compact === true);
			await t.check(`${at}: no head, name or state is cut off`, !!m && m.cut.length === 0, m && `cut: ${m.cut.join(', ')}`);
			await t.check(`${at}: no word in the table is broken across lines`, !!m && m.broken.length === 0, m && `broken: ${m.broken.join(', ')}`);
			await t.check(`${at}: every word stays inside its own column`, !!m && m.spill.length === 0, m && `spills: ${m.spill.join(', ')}`);
			await t.check(`${at}: the computer heads do not overlap`, !!m && !m.overlap && m.hosts.length === 7 && m.hosts.every(Boolean), m && JSON.stringify(m.hosts));
			const heads = updateHeadMismatches(m, job);
			await t.check(`${at}: every column shows its computer's name, title and state, in order`, heads.length === 0, heads.slice(0, 6).join('; '));
			await t.check(`${at}: every app shows a state on every computer`, !!m && m.rows.length === apps.length && m.rows.every((r) => r.app && r.cells.length === 7 && r.cells.every((c) => c.text)),
				m && JSON.stringify(m.rows.filter((r) => !r.app || r.cells.length !== 7 || r.cells.some((c) => !c.text)).map((r) => r.app)));
			const agy = appRow(m, 'Antigravity CLI');
			await t.check(`${at}: the failed update is shown as a red word with its cause in the tip`, !!agy && agy.cells.some((c) => c.crit && c.text === 'failed' && c.tip.startsWith('Installer failed')));
			await t.check(`${at}: the step for the user is shown as a word`, !!m && m.rows.some((r) => r.app === 'Codex Desktop' && r.cells.some((c) => c.warn && c.text === 'quit')));
			await t.check(`${at}: a computer without results says so once, under its head`, !!m && m.hosts.filter((h) => /no results$/.test(h)).length === 3);
			await t.check(`${at}: no sideways page scroll`, !!m && !m.sideways);
			const want = expectedUpdateCells(job, m?.compact !== false);
			const bad = updateCellMismatches(m, want);
			await t.check(`${at}: every cell says what the run reported for its app on the computer above it`, bad.length === 0, bad.slice(0, 6).join('; '));
			const swap = () => t.page.evaluate(() => {
				const item = [...document.querySelectorAll('.ut-item')].find((i) => i.querySelector('.ut-app')?.textContent.trim() === 'Antigravity CLI');
				const cells = [...item.querySelectorAll('.ut-cell')];
				const [a, b] = [cells[2], cells[3]];
				const mark = document.createComment('swap');
				a.replaceWith(mark); b.replaceWith(a); mark.replaceWith(b);
			});
			await swap();
			const swapped = updateCellMismatches(await measure(), want);
			await swap();
			await t.check(`${at}: the cell check catches a failure moved under the wrong computer`,
				swapped.some((b) => b.startsWith('Antigravity CLI | Ubuntu: "failed"')) && swapped.some((b) => b.startsWith('Antigravity CLI | Nas1: "✓"')), swapped.join('; '));
			const swapNames = () => t.page.evaluate(() => {
				const heads = [...document.querySelectorAll('[data-probe="update-card"] .ut-host')];
				const [a, b] = [heads[2], heads[3]];
				for (const sel of ['.ut-hname .cap', '.ut-hs']) {
					const [x, y] = [a.querySelector(sel), b.querySelector(sel)];
					[x.textContent, y.textContent] = [y.textContent, x.textContent];
				}
			});
			await swapNames();
			const renamed = await measure();
			await swapNames();
			const renamedCells = updateCellMismatches(renamed, want);
			const renamedHeads = updateHeadMismatches(renamed, job);
			await t.check(`${at}: swapping only the shown computer names puts Nas1's failure under "Ubuntu" and is caught`,
				renamedCells.some((b) => b.startsWith('Antigravity CLI | Ubuntu: "failed"')) && renamedHeads.some((b) => b.startsWith('column 3:')) && renamedHeads.some((b) => b.startsWith('column 4:')),
				[...renamedHeads, ...renamedCells].slice(0, 8).join('; '));
			const moveNone = (back) => t.page.evaluate((back) => {
				const heads = [...document.querySelectorAll('[data-probe="update-card"] .ut-host')];
				const odroid = heads.find((h) => h.title === 'Odroid');
				const ubuntu = heads.find((h) => h.title === 'Ubuntu');
				const [from, to] = back ? [ubuntu, odroid] : [odroid, ubuntu];
				for (const el of [...from.children].filter((c) => !c.matches('.ut-hname'))) to.append(el);
			}, back);
			await moveNone(false);
			const moved = updateHeadMismatches(await measure(), job);
			await moveNone(true);
			await t.check(`${at}: a "no results" moved under another computer is caught`,
				moved.some((b) => b.includes('(Ubuntu): state')) && moved.some((b) => b.includes('(Odroid): state')), moved.join('; '));
			const restored = await measure();
			await t.check(`${at}: the swaps were put back`, updateCellMismatches(restored, want).join('; ') === bad.join('; ') && updateHeadMismatches(restored, job).join('; ') === heads.join('; '));
			for (const r of job.results.filter((r) => r.status === 'updated' && r.version.length > 8)) {
				const cell = appRow(m, r.appLabel)?.cells.find((c) => c.host === HOST_LABELS[r.platform]);
				await t.check(`${at}: ${r.appLabel} on ${HOST_LABELS[r.platform]} names ${r.version} only if it fits, else says "updated", and keeps the version in its label and tip`,
					!!cell && (cell.text === 'updated' || cell.text === `→${r.version}`) && cell.label === `Updated to ${r.version}` && cell.tip.includes(r.version), JSON.stringify(cell));
			}
			const timedOut = appRow(m, 'OMP')?.cells.find((c) => c.host === 'Nas1');
			await t.check(`${at}: the timed-out computer reads "timed out" in full, as a warning`, timedOut?.text === 'timed out' && timedOut.warn && timedOut.label === 'Timed out', JSON.stringify(timedOut));
			const muse = appRow(m, 'Muse Code');
			const moved2 = muse?.cells.find((c) => c.host === 'Ubuntu');
			const stale = muse?.cells.find((c) => c.host === 'Mac');
			await t.check(`${at}: Ubuntu's Muse (updated, models failed) and Mac's (models failed) read as two different red failures`,
				moved2?.crit && stale?.crit && moved2.text === 'updated models failed' && stale.text === 'models failed'
					&& moved2.label === 'Updated, model refresh failed' && stale.label === 'Model refresh failed', JSON.stringify([moved2, stale]));
			await toggle('Muse Code');
			await t.until(`${at}: Muse Code's details give each computer's full result and the repair step`, () => {
				const li = [...document.querySelectorAll('.ut-details li')].map((l) => l.textContent);
				return li.some((l) => l.startsWith('Ubuntu') && l.includes('Updated, model refresh failed') && l.includes('1.2.3 to 1.2.4') && l.includes('Open Muse once'))
					&& li.some((l) => l.startsWith('Mac') && l.includes('Model refresh failed') && l.includes('Open Muse once'));
			}, null, { timeout: 5000 });
			await toggle('Muse Code');
			await t.until(`${at}: Muse Code's details close`, () => !document.querySelector('.ut-details'), null, { timeout: 5000 });
			const restart = appRow(m, restartRow.appLabel)?.cells.find((c) => c.host === 'Windows');
			await t.check(`${at}: a failed restart shows "failed" in red`, restart?.text === 'failed' && restart.crit, JSON.stringify(restart));
			await t.check(`${at}: its cell still says "restart failed" to screen readers and in its tip`,
				restart?.full === 'restart failed' && restart.label === 'Updated, restart failed' && restart.tip.startsWith('Updated, restart failed'), JSON.stringify(restart));
			await toggle('Codex Desktop');
			await t.until(`${at}: Codex Desktop's details give Windows' full version`, () => [...document.querySelectorAll('.ut-details li')].some((li) => li.textContent.startsWith('Windows') && li.textContent.includes('26.1101.9.0 to 26.1113.36452.0')), null, { timeout: 5000 });
			await toggle(restartRow.appLabel);
			await t.until(`${at}: ${restartRow.appLabel}'s details say Windows' restart failed`, () => [...document.querySelectorAll('.ut-details li')].some((li) => li.textContent.startsWith('Windows') && li.textContent.includes('restart failed')), null, { timeout: 5000 });
			await t.until(`${at}: the details have stopped moving`, () => document.querySelector('[data-probe="update-card"]').getAnimations({ subtree: true }).every((a) => a.playState !== 'running'), null, { timeout: 5000 });
			await t.check(`${at}: the open details keep every word whole`, await t.page.evaluate(() => {
				const uls = [...document.querySelectorAll('.ut-details')];
				return uls.length === 2 && uls.every((ul) => ul.scrollWidth <= ul.clientWidth + 1) && document.documentElement.scrollWidth <= innerWidth + 1;
			}));
			await t.shot(`update-apps-phone-${width}-details`, `Codex Desktop and ${restartRow.appLabel} open on a ${width} px ${what}: the full MSIX version, and Windows says its restart failed`);
			await toggle('Codex Desktop');
			await toggle(restartRow.appLabel);
			await t.until(`${at}: the details close`, () => !document.querySelector('.ut-details'), null, { timeout: 5000 });
			await t.shot(`update-apps-phone-${width}`, `Update apps open on a ${width} px ${what}`);
		}
	},

	async 'accounts: Update apps on a 1920 desktop keeps its full words in one line per app'(t) {
		for (const [width, height] of [[1920, 1080], [1280, 800]]) {
			const at = `${width} px`;
			const job = updateJob({ restartFailed: true, contract: true });
			await open(t, fakeServer({ update: job }), { width, height });
			await t.until(`${at}: the Update apps table is open`, () => !!document.querySelector('[data-probe="update-card"] .upd-table'), null, { timeout: 15000, hard: true });
			await t.page.evaluate(() => document.fonts.ready);
			const m = await t.page.evaluate(measureUpdateTable, updateWords(job));
			const bad = updateCellMismatches(m, expectedUpdateCells(job, false));
			await t.check(`${at}: every cell says its full words under the computer above it ("restart failed" on Windows)`, bad.length === 0, bad.slice(0, 6).join('; '));
			const heads = updateHeadMismatches(m, job);
			await t.check(`${at}: every column shows its computer's full name, title and state, in order`, heads.length === 0, heads.slice(0, 6).join('; '));
			await t.check(`${at}: the App column head is shown`, m?.appHead === 'App');
			await t.check(`${at}: a desktop has room for every full word, so the table is wide`, m?.compact === false);
			await t.check(`${at}: no head, name or state is cut off`, !!m && m.cut.length === 0, m && `cut: ${m.cut.join(', ')}`);
			await t.check(`${at}: the computers keep their full names`, !!m && m.hosts.slice(0, 2).join('|') === 'Mac|Windows' && m.hosts.some((h) => h.startsWith('Alexis PC')));
			await t.check(`${at}: cells keep their full words`, !!m && m.rows.some((r) => r.cells.some((c) => c.text === 'current')) && m.rows.some((r) => r.cells.some((c) => c.text === 'quit to finish')));
			await t.check(`${at}: no word broken and nothing spills`, !!m && m.broken.length === 0 && m.spill.length === 0 && !m.overlap, m && `${m.broken} | ${m.spill}`);
			if (width === 1920) {
				const cells = m?.rows.flatMap((r) => r.cells) || [];
				await t.check(`${at}: the MSIX and the T3 nightly are named in full`, cells.some((c) => c.text === '→ 26.1113.36452.0') && cells.some((c) => c.text === '→ 0.1.10-nightly.20261113.4616'));
				const apps = m?.rows.map((r) => r.app) || [];
				await t.check(`${at}: Grok Build has its own row and the retired Cursor CLI has none`, apps.includes('Grok Build') && !apps.some((a) => /cursor/i.test(a)), apps.join(', '));
			}
			await t.shot(`update-apps-desktop-${width}`, `Update apps on a ${width} desktop`);
		}
	},

	async 'accounts: a full run of every app on seven computers fits a phone and a desktop'(t) {
		const job = updateJob({ everyComputer: true });
		const apps = appsOf(job);
		const broken = job.results.find((r) => r.platform === 'alexis' && r.appId === 'mistral-vibe');
		const [words, ...commands] = broken.message.split('\n');
		const longPath = job.results.find((r) => r.platform === 'odroid' && r.appId === 'mistral-vibe').diagnostics.owner.executable;
		await t.equal('the run has no app twice on a computer', job.results.length, apps.length * HOST_IDS.length);
		await t.equal('the run has a row for every app on every computer', new Set(job.results.map((r) => `${r.platform}|${r.appId}`)).size, apps.length * HOST_IDS.length);
		await t.equal('the broken row names two commands', commands.length, 2);
		for (const [width, height, phone] of [[390, 844, true], [1440, 900, false]]) {
			const at = `${width} px`;
			await open(t, fakeServer({ update: job }), { width, height, phone });
			if (phone) await t.page.click('[data-probe="update-card"] .upd-head');
			await t.until(`${at}: the Update apps table opens`, () => !!document.querySelector('[data-probe="update-card"] .upd-table'), null, { timeout: 10000, hard: true });
			await t.until(`${at}: the card has stopped moving`, () => document.querySelector('[data-probe="update-card"]').getAnimations({ subtree: true }).every((a) => a.playState !== 'running'), null, { timeout: 5000 });
			await t.page.evaluate(() => document.fonts.ready);
			const m = await t.page.evaluate(measureUpdateTable, updateWords(job));
			await t.check(`${at}: every app with a state on each of seven computers`, m?.rows.length === apps.length && m.rows.every((r) => r.app && r.cells.length === 7 && r.cells.every((c) => c.text)), m && JSON.stringify(m.rows.map((r) => [r.app, r.cells.length])));
			const heads = updateHeadMismatches(m, job);
			await t.check(`${at}: every column shows its computer, and none says "no results"`, heads.length === 0, heads.slice(0, 6).join('; '));
			const bad = updateCellMismatches(m, expectedUpdateCells(job, m?.compact !== false));
			await t.check(`${at}: every cell says what the run reported`, bad.length === 0, bad.slice(0, 6).join('; '));
			await t.check(`${at}: nothing is cut off, broken, spilled or overlapping`, !!m && !m.cut.length && !m.broken.length && !m.spill.length && !m.overlap && !m.sideways, m && JSON.stringify([m.cut, m.broken, m.spill, m.overlap, m.sideways]));
			await t.page.evaluate(() => [...document.querySelectorAll('.ut-item')].find((i) => i.querySelector('.ut-app')?.textContent.trim() === 'Mistral Vibe').querySelector('button.ut-row').click());
			await t.until(`${at}: Mistral Vibe's details say it is broken and give both repair commands on their own lines`, ({ words, commands }) => [...document.querySelectorAll('.ut-details li')].some((li) => li.textContent.startsWith('Alexis PC') && li.textContent.includes(words) && [...li.querySelectorAll('.ut-cmd')].map((c) => c.textContent).join('|') === commands.join('|')), { words, commands }, { timeout: 5000 });
			await t.until(`${at}: the details have stopped moving`, () => document.querySelector('[data-probe="update-card"]').getAnimations({ subtree: true }).every((a) => a.playState !== 'running'), null, { timeout: 5000 });
			await t.check(`${at}: resting on the broken row's cell names both commands`, await t.page.evaluate((commands) => [...document.querySelectorAll('.ut-cell')].some((c) => commands.every((command) => c.title.split('\n').includes(command))), commands));
			await t.check(`${at}: a neighbour with a long path is shown in full and pushes no command out`, await t.page.evaluate((path) => {
				const card = document.querySelector('[data-probe="update-card"]').getBoundingClientRect();
				const li = [...document.querySelectorAll('.ut-details li')];
				return li.some((l) => l.textContent.includes(path)) && [...li, ...document.querySelectorAll('.ut-cmd')].every((el) => el.getBoundingClientRect().right <= card.right && el.scrollWidth <= el.clientWidth + 1);
			}, longPath));
			await t.check(`${at}: the details stay inside the page`, await t.page.evaluate(() => {
				const ul = document.querySelector('.ut-details');
				return ul.scrollWidth <= ul.clientWidth + 1 && document.documentElement.scrollWidth <= innerWidth + 1;
			}));
			await t.page.evaluate(() => document.querySelector('.ut-details').scrollIntoView({ block: 'end' }));
			for (const [i, command] of commands.entries()) {
				await t.page.click(`.ut-cmd >> nth=${i}`);
				await t.equal(`${at}: one press selects command ${i + 1} and nothing else`, await t.page.evaluate(() => getSelection().toString().trim()), command);
			}
			await t.page.evaluate(() => getSelection().removeAllRanges());
			await t.shot(`update-apps-every-row-${width}`, `${job.results.length} rows at ${width} px with Mistral Vibe's repair commands open`);
		}
	},

	async 'accounts: on a phone the cards stack, Update apps folds to its line, nothing runs sideways'(t) {
		const server = fakeServer({ update: updateJob() });
		await open(t, server, { width: 390, height: 844, phone: true });
		await t.check('one column', await t.page.evaluate(() => document.querySelectorAll('.ac-col').length === 1));
		await t.check('Update apps first and folded', await t.page.evaluate(() => {
			const card = document.querySelector('.ac-col .ac-card');
			return card?.dataset.probe === 'update-card' && card.querySelector('.upd-head')?.getAttribute('aria-expanded') === 'false';
		}));
		await t.check('no sideways page scroll', await t.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1));
		await t.check('Retry failed is offered and fits the phone', await t.page.evaluate(() => {
			const button = document.querySelector('[data-probe="update-retry"]');
			if (!button || !button.offsetParent) return false;
			const rect = button.getBoundingClientRect();
			return rect.width > 0 && rect.left >= 0 && rect.right <= innerWidth;
		}));
		await t.shot('update-retry-phone', 'Update apps on a 390 px phone: the counts line and Retry failed fit');
		await t.audit('accounts phone');
		await t.page.click(`${row('codex:two')} .acc-email`);
		await t.until('Details is a bottom sheet', () => {
			const d = document.querySelector('.details');
			return !!d && Math.abs(d.getBoundingClientRect().bottom - innerHeight) < 2 && d.getBoundingClientRect().left === 0;
		}, null, { timeout: 10000 });
	},

	async 'accounts: Details reaches the right edge beside a left rail'(t) {
		const server = fakeServer();
		await open(t, server, { width: 678, height: 466, phone: true, duo: true, safe: '0,0,34,84' });
		await t.page.click(`${row('codex:two')} .acc-email`);
		await t.until('Details shows the account', () => document.querySelector('.details .dt-title')?.textContent === 'codex.second@example.invalid', null, { timeout: 10000 });
		const rect = await t.page.evaluate(() => {
			const box = (el) => { const r = el.getBoundingClientRect(); return { x: r.x, r: r.right, y: r.y, w: r.width }; };
			return { details: box(document.querySelector('.details')), rail: box(document.querySelector('.rail')), w: innerWidth };
		});
		await t.check('Details starts at the rail and reaches the right edge, with no rail-width gap', rect.details.x >= rect.rail.r - 0.5 && Math.abs(rect.details.r - rect.w) < 1, JSON.stringify(rect));
		await t.page.keyboard.press('Escape');
	},
};
