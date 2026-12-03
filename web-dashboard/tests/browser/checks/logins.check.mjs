// Logins (Central Logins step 1) on Accounts & Settings: the real GET /api/accounts/logins answers a read-only view
// with no secret field, and the plate draws every row of the device fixture (web-dashboard/leptos/fixtures/
// logins-view.json, invented names only) as one aligned line on a desktop and as three short lines on a phone, with
// no sideways scroll. LOOK: the two screenshots.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const FIXTURE = JSON.parse(fs.readFileSync(path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../leptos/fixtures/logins-view.json'), 'utf8'));
const ROWS = '.route:not([hidden]) .lg-plate .lg-row:not(.lg-headrow)';
const ALLOWED = ['id', 'provider', 'providerLabel', 'account', 'computer', 'tool', 'location', 'kind', 'kindLabel', 'endsAt', 'endsText', 'renewer', 'health', 'healthText', 'lastRenewal', 'readAt', 'lastChangedAt'];

const noSideways = async (t, name) => t.check(name, await t.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1));

const VALUE_CELLS = ['lg-comp', 'lg-tool', 'lg-where', 'lg-kind', 'lg-ends', 'lg-renew', 'lg-h'];

const measureCells = (t) => t.page.evaluate(({ rows, names }) => {
	const textRange = (el) => {
		const range = document.createRange();
		range.selectNodeContents(el);
		return range;
	};
	const visible = (el) => el.getClientRects().length > 0;
	const cells = [...document.querySelectorAll(rows)].flatMap((row) => [...row.children].filter((c) => names.some((n) => c.classList.contains(n))));
	const heads = [...document.querySelectorAll('.route:not([hidden]) .lg-plate .lg-headrow > span')].filter(visible);
	const isCut = (c) => c.scrollWidth > c.clientWidth + 1 || textRange(c).getBoundingClientRect().width > c.clientWidth + 1;
	const describe = (c) => `${c.className}: ${c.textContent} ${Math.round(textRange(c).getBoundingClientRect().width)}/${c.clientWidth}`;
	const accounts = [...document.querySelectorAll(`${rows} > .lg-acct`)];
	return {
		cells: cells.length,
		cut: cells.filter(isCut).map(describe),
		headsCut: heads.filter(isCut).map(describe),
		wrapped: cells.filter((c) => textRange(c).getClientRects().length > 1).map(describe),
		kinds: [...document.querySelectorAll(`${rows} > .lg-kind`)].map((c) => ({ text: c.textContent, cut: isCut(c) })),
		accountsUntitled: accounts.filter((a) => isCut(a) && a.title !== a.textContent).map(describe),
		compact: heads.length === 0,
	};
}, { rows: ROWS, names: VALUE_CELLS });

const staticRow = (health, healthText) => ({
	id: 'static:0a1b2c3d:nas1',
	provider: 'claude',
	providerLabel: 'Claude',
	account: 'sam@alpha.example',
	computer: 'Nas1',
	tool: 'Claude Code token',
	location: 'AAC logins folder',
	kind: 'static',
	kindLabel: 'Static token',
	endsText: health === 'ok' ? 'in 11 months' : 'Not known',
	renewer: 'You, by hand',
	health,
	healthText,
	lastRenewal: health === 'ok' ? 'delivered 1 hour ago' : '',
});

const loginsView = (row, needsYou) => ({ version: 1, generatedAt: new Date().toISOString(), counts: { total: 1, needsYou, expiring: 0 }, notes: [], rows: [row] });

const deliveryView = (holderState) => ({
	version: 1,
	generatedAt: new Date().toISOString(),
	checkedAt: new Date().toISOString(),
	computers: [{ id: 'nas1', label: 'Nas1', state: 'enrolled', host: 'nas1-test', seenKey: '', profiles: [] }],
	accounts: [{ id: 'claude:sam', provider: 'claude', label: 'sam@alpha.example' }],
	kinds: [{ kind: 'claude-token', label: 'Claude setup-token token', providers: ['claude'] }],
	logins: [{
		loginId: '0a1b2c3d',
		kind: 'claude-token',
		provider: 'claude',
		account: 'claude:sam',
		accountLabel: 'sam@alpha.example',
		fingerprint: 'sha256:0011223344556677',
		expiresAt: '2027-11-20T00:00:00Z',
		endsText: '2027-11-20',
		health: 'ok',
		holders: [{ computer: 'nas1', deliveredAt: '2026-12-02T20:00:00Z', fingerprint: holderState === 'ok' ? 'sha256:0011223344556677' : '', state: holderState, profiles: [] }],
	}],
});

export const tests = {
	async 'logins: the real route reads only and carries no secret field'(t) {
		await t.app.open({ page: 'accounts' });
		const answer = await t.page.evaluate(async () => {
			const r = await fetch('/api/accounts/logins', { credentials: 'same-origin', cache: 'no-store' });
			return { status: r.status, store: r.headers.get('cache-control'), text: await r.text() };
		});
		await t.check('GET answers 200', answer.status === 200, answer);
		await t.check('no-store', /no-store/.test(answer.store || ''), answer.store);
		const view = JSON.parse(answer.text);
		await t.check('view version 1', view.version === 1, view.version);
		const keys = [...new Set((view.rows || []).flatMap((row) => Object.keys(row)))];
		await t.check('rows carry only the allowlisted fields', keys.every((k) => ALLOWED.includes(k)), keys);
		const leak = answer.text.match(/sk-[A-Za-z0-9]|eyJ[A-Za-z0-9_-]{8}|access_?token|refresh_?token|cookie|Bearer |\/home\/|\/Users\/|\.claude\/|\.codex\/|auth\.json/i);
		await t.check('no credential-shaped text', leak === null, leak && leak[0]);
	},

	async 'logins: every row drawn on a desktop and a phone'(t) {
		await t.newContext({ viewport: { width: 1920, height: 1080 }, deviceScaleFactor: 1, serviceWorkers: 'block', timezoneId: 'UTC' });
		await t.app.stub('/api/accounts/logins', { ...FIXTURE, generatedAt: new Date().toISOString() });
		// the registry answered empty, so no account but the fixture's can reach a screenshot
		await t.app.stub('/api/accounts/registry', { providers: [], accounts: [], jobs: [], trash: [] });
		await t.app.noResets();
		await t.app.open({ page: 'accounts' });
		await t.until('every login row is drawn', (n) => document.querySelectorAll(n).length > 0, ROWS, { timeout: 30000 });
		await t.check('one line per fixture row', await t.page.locator(ROWS).count() === FIXTURE.rows.length);
		await t.check('the head counts', /15 logins · 3 need you · 1 ends soon/.test(await t.page.locator('.lg-plate .plate-meta').innerText()));
		await t.check('a CAPTCHA wait reads in the critical tone', await t.page.locator(`${ROWS} .lg-h.crit`).count() === 3);
		const places = await t.page.locator(`${ROWS} .lg-where`).allInnerTexts();
		await t.check('every row says where its login lives', places.length === FIXTURE.rows.length && places.every((p, i) => p === FIXTURE.rows[i].location), places);
		await t.page.locator('.lg-plate').scrollIntoViewIfNeeded();
		await t.crop('logins-desktop', '.lg-plate', 'Logins plate at 1920: header row, then 15 one-line rows, the three that need you first in red, then the one ending soon in amber; every health word on one line; long account ends with an ellipsis');
		await noSideways(t, 'no sideways scroll at 1920');
		await t.viewport(390, 844);
		await t.page.waitForTimeout(600);
		await t.check('the header row is hidden on a phone', await t.page.locator('.lg-headrow').isHidden());
		const tall = await t.page.locator(ROWS).first().evaluate((el) => el.getBoundingClientRect().height);
		await t.check('a phone row is three short lines, four when a value wraps', tall > 30 && tall < 85, tall);
		const measured = await t.page.evaluate((rows) => {
			const names = ['lg-comp', 'lg-tool', 'lg-ends', 'lg-kind', 'lg-where', 'lg-renew', 'lg-h'];
			const cells = [...document.querySelectorAll(rows)].flatMap((row) => [...row.children].filter((c) => names.some((n) => c.classList.contains(n))));
			const textWidth = (el) => {
				const range = document.createRange();
				range.selectNodeContents(el);
				return range.getBoundingClientRect().width;
			};
			return { cells: cells.length, cut: cells.filter((c) => c.scrollWidth > c.clientWidth + 1 || textWidth(c) > c.clientWidth + 1).map((c) => `${c.textContent} ${Math.round(textWidth(c))}/${c.clientWidth}`) };
		}, ROWS);
		await t.check('no value or health word is cut at 390', measured.cells === FIXTURE.rows.length * 7 && measured.cut.length === 0, JSON.stringify(measured));
		const longest = await t.page.evaluate((rows) => {
			const row = document.querySelector(rows);
			const words = { 'lg-h': ['Another computer answered', 'Another login under this id', 'Keychain not readable'], 'lg-renew': ['AAC runner on Ubuntu'] };
			const found = [];
			for (const [cls, list] of Object.entries(words)) {
				const cell = row.querySelector(`:scope > .${cls}`);
				const before = cell.textContent;
				for (const word of list) {
					cell.textContent = word;
					const range = document.createRange();
					range.selectNodeContents(cell);
					const width = range.getBoundingClientRect().width;
					if (cell.scrollWidth > cell.clientWidth + 1 || width > cell.clientWidth + 1) found.push(`${word} ${Math.round(width)}/${cell.clientWidth}`);
				}
				cell.textContent = before;
			}
			return found;
		}, ROWS);
		await t.check('the longest health and renewer words the server sends wrap instead of being cut at 390', longest.length === 0, JSON.stringify(longest));
		const renewers = await t.page.locator(`${ROWS} .lg-renew`).allInnerTexts();
		await t.check('every renewer reads in full at 390', renewers.length === FIXTURE.rows.length && renewers.every((r, i) => r.replace(/\s+/g, ' ') === FIXTURE.rows[i].renewer), renewers);
		const dates = t.page.locator(`${ROWS} .lg-dates time`);
		const dateWords = (await dates.allInnerTexts()).join('|');
		await t.check('inventory rows show the read and observed change dates in the display zone (Eastern), not UTC, on a device set to UTC',
			dateWords === 'Last read Dec 2, 2:40 PM|Last changed Dec 2, 2:15 PM|Last read Dec 2, 2:35 PM|Last read Dec 2, 2:40 PM', dateWords);
		const dateLayout = await dates.evaluateAll((items) => items.map((item) => {
			const range = document.createRange();
			range.selectNodeContents(item);
			const { left, right } = range.getBoundingClientRect();
			const row = item.closest('.lg-row').getBoundingClientRect();
			return range.getClientRects().length === 1 && left >= row.left - 1 && right <= row.right + 1;
		}));
		await t.check('each date fits as one uncut phrase at 390', dateLayout.length === 4 && dateLayout.every(Boolean), dateLayout);
		await noSideways(t, 'no sideways scroll at 390');
		await t.page.locator('.lg-plate').scrollIntoViewIfNeeded();
		await t.crop('logins-phone', '.lg-plate', 'Logins plate at 390: each login three short lines (account | health; computer, tool, end; kind, where it lives, renewer); a long value wraps to two balanced lines, never an ellipsis; with read and change dates underneath when available');
		await t.audit('accounts with logins at 390');
	},

	async 'logins: ordinary values read in full at 960, on a Duo and at 1920'(t) {
		await t.newContext({ viewport: { width: 960, height: 900 }, deviceScaleFactor: 1, serviceWorkers: 'block' });
		await t.app.stub('/api/accounts/logins', { ...FIXTURE, generatedAt: new Date().toISOString() });
		await t.app.stub('/api/accounts/registry', { providers: [], accounts: [], jobs: [], trash: [] });
		await t.app.noResets();
		await t.app.open({ page: 'accounts' });
		await t.until('every login row is drawn', (n) => document.querySelectorAll(n).length > 0, ROWS, { timeout: 30000, hard: true });
		const poses = [
			{ name: '960', width: 960, height: 900, compact: false },
			{ name: 'Duo open landscape 951', width: 951, height: 669, compact: false },
			{ name: 'Duo open upright 669', width: 669, height: 869, compact: true },
			{ name: '1920', width: 1920, height: 1080, compact: false },
		];
		for (const pose of poses) {
			await t.viewport(pose.width, pose.height);
			await t.page.waitForTimeout(600);
			const m = await measureCells(t);
			await t.check(`the ${pose.compact ? 'compact' : 'column'} layout at ${pose.name}`, m.compact === pose.compact, JSON.stringify({ compact: m.compact }));
			await t.check(`no value or health word is cut at ${pose.name}`, m.cells === FIXTURE.rows.length * VALUE_CELLS.length && m.cut.length === 0, JSON.stringify({ cells: m.cells, cut: m.cut }));
			await t.check(`Browser session reads in full at ${pose.name}`, m.kinds.some((k) => k.text === 'Browser session' && !k.cut), JSON.stringify(m.kinds));
			await t.check(`no column heading is cut at ${pose.name}`, m.headsCut.length === 0, JSON.stringify(m.headsCut));
			await t.check(`a shortened account carries its full name as its title at ${pose.name}`, m.accountsUntitled.length === 0, JSON.stringify(m.accountsUntitled));
			if (pose.name === '1920') await t.check('every value stays on one line at 1920', m.wrapped.length === 0, JSON.stringify(m.wrapped));
			await noSideways(t, `no sideways scroll at ${pose.name}`);
		}
		await t.viewport(960, 900);
		await t.page.waitForTimeout(600);
		await t.page.locator('.lg-plate').scrollIntoViewIfNeeded();
		await t.crop('logins-960', '.lg-plate', 'Logins plate at 960: header row and aligned columns; a value too long for its column (Browser session, AAC runner on Ubuntu) wraps to a second balanced line inside it, never an ellipsis; only a long account ends with an ellipsis');
	},

	async 'logins: Check computers updates the list above it on the same page'(t) {
		await t.newContext({ viewport: { width: 1360, height: 900 }, deviceScaleFactor: 1, serviceWorkers: 'block' });
		let checked = false;
		const reads = [];
		await t.page.route((u) => new URL(u).pathname === '/api/accounts/logins', async (route) => {
			if (route.request().method() !== 'GET') return route.continue();
			reads.push(checked ? 'after' : 'before');
			await route.fulfill({ json: checked ? loginsView(staticRow('needs_you', 'Another login under this id'), 1) : loginsView(staticRow('ok', 'Delivered'), 0) });
		});
		await t.page.route((u) => new URL(u).pathname === '/api/accounts/logins/delivery', async (route) => {
			if (route.request().method() !== 'GET') return route.continue();
			await route.fulfill({ json: deliveryView(checked ? 'other-account' : 'ok') });
		});
		const checks = [];
		await t.page.route((u) => new URL(u).pathname === '/api/accounts/logins/delivery/check', async (route) => {
			checks.push(route.request().method());
			checked = true;
			await route.fulfill({ json: deliveryView('other-account') });
		});
		await t.app.stub('/api/accounts/registry', { providers: [], accounts: [], jobs: [], trash: [] });
		await t.app.noResets();
		await t.app.open({ page: 'accounts' });
		const health = `${ROWS} .lg-h`;
		await t.until('the delivered login is listed as Delivered', (sel) => document.querySelector(sel)?.textContent === 'Delivered', health, { timeout: 30000, hard: true });
		await t.until('the static logins show Nas1 ok', () => /Nas1 ok/.test(document.querySelector('[data-probe="ld-row:0a1b2c3d"] .ld-where')?.textContent || ''), null, { timeout: 10000, hard: true });
		await t.check('the head counts one login and nothing that needs you', (await t.page.locator('.lg-plate .plate-meta').innerText()).trim() === '1 login');
		const address = new URL(t.page.url()).pathname;
		const readsBefore = reads.length;
		await t.page.locator('[data-probe="ld-check"]').click();
		await t.until('the static logins show another account on Nas1', () => /Nas1 another account/.test(document.querySelector('[data-probe="ld-row:0a1b2c3d"] .ld-where')?.textContent || ''), null, { timeout: 10000, hard: true });
		await t.until('the list above reads the new health', (sel) => document.querySelector(sel)?.textContent === 'Another login under this id', health, { timeout: 10000 });
		await t.check('one computer check was sent', checks.length === 1 && checks[0] === 'POST', JSON.stringify(checks));
		await t.check('the list was read again after the check', reads.length > readsBefore && reads.at(-1) === 'after', JSON.stringify(reads));
		await t.check('the holder health reads Another login under this id in the critical tone', await t.page.locator(health).first().evaluate((el) => el.textContent === 'Another login under this id' && el.classList.contains('crit')));
		const meta = (await t.page.locator('.lg-plate .plate-meta').innerText()).trim();
		await t.check('the head counts the login that needs you', meta === '1 login · 1 needs you', meta);
		await t.check('the page stayed on Accounts', new URL(t.page.url()).pathname === address && address === '/app/accounts', `${address} -> ${new URL(t.page.url()).pathname}`);
		await t.page.locator('.lg-plate').scrollIntoViewIfNeeded();
		await t.crop('logins-after-check', '.lg-plate', 'After Check computers at 1360: the list row reads Another login under this id in red and the head says 1 login · 1 needs you; the static logins below say Nas1 another account');
		for (const [name, width, height] of [['390', 390, 844], ['Duo open upright 669', 669, 869]]) {
			await t.viewport(width, height);
			await t.page.waitForTimeout(600);
			const m = await measureCells(t);
			await t.check(`the updated row reads in full at ${name}`, m.compact && m.cells === VALUE_CELLS.length && m.cut.length === 0 && await t.page.locator(health).first().innerText() === 'Another login under this id', JSON.stringify({ compact: m.compact, cut: m.cut }));
			await noSideways(t, `no sideways scroll after the check at ${name}`);
		}
	},
};
