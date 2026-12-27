import { notRun } from '../asked.mjs';
import { homeAccounts, homeProfiles } from '../home-fixture.mjs';

const NOW = Math.floor(Date.now() / 60_000) * 60_000;

const rustHomeOn = (t) => t.args.rustHome !== '0';
const homeOffered = (t) => t.args.homeView !== 'off';
const fixtureBuilderOn = (t) => t.args.rustHome !== '0';

function nextHomeView(t) {
	return t.page.waitForRequest((request) => homePath(request.url()), { timeout: 60000 }).then(async (request) => {
		const answer = await t.page.waitForResponse((r) => r.request() === request, { timeout: 60000 });
		return {
			status: answer.status(),
			etag: answer.headers().etag ?? null,
			body: await answer.json().catch(() => null),
			context: (() => { try { return JSON.parse(decodeURIComponent(request.headers()['x-aac-home-context'] || '')); } catch { return null; } })(),
		};
	});
}

const homeDom = (t) => t.page.evaluate(() => document.querySelector('.route:not([hidden]) .home')?.outerHTML ?? '');

const homeWords = (t) => t.page.evaluate(() => {
	const words = (selector) => [...document.querySelectorAll(`.route:not([hidden]) .home ${selector}`)]
		.map((element, index) => ({ id: element.dataset.row ?? `card ${index}`, words: element.innerText.replace(/\s+/g, ' ').trim() }));
	return { rows: words('.hrow'), cards: words('.hcard') };
});

const saysOf = (home, id) => [...home.rows, ...home.cards].find((entry) => entry.id === id)?.words ?? '';

const servedWords = (view) => [
	...view.sections.flatMap((section) => section.rows).map((row) => ({ id: row.id, meters: row.cells })),
	...view.cards.map((card, index) => ({ id: `card ${index}`, meters: card.meters })),
].flatMap(({ id, meters }) => meters.filter((meter) => meter.key)
	.flatMap((meter) => (meter.hasValue ? [`${meter.valueText}%`] : [meter.naText, meter.naSub]))
	.filter((word) => word).map((word) => ({ id, word })));

const saysServed = (t, name, view) => t.until(name, (told) => {
	const home = document.querySelector('.route:not([hidden]) .home');
	const cards = [...home.querySelectorAll('.hcard')];
	return told.every(({ id, word }) => (home.querySelector(`.hrow[data-row="${id}"]`) ?? cards[Number(id.slice('card '.length))])?.innerText.replace(/\s+/g, ' ').includes(word));
}, servedWords(view), { timeout: 15000, hard: true });

function keepMinuteTimers() {
	const start = window.setInterval;
	window.minuteTimers = [];
	window.setInterval = (run, ms, ...rest) => {
		if (ms === 60_000) window.minuteTimers.push(run);
		return start(run, ms, ...rest);
	};
}

const headerEnds = (t, name, end) => t.until(name, (words) => document.querySelector('.status-line')?.textContent.trim().endsWith(words), end, { timeout: 15000, hard: true });

const homePath = (u) => new URL(u).pathname === '/api/views/home';

const homeShown = (t) => t.page.evaluate(() => {
	const home = document.querySelector('.route:not([hidden]) .home');
	const words = (selector) => [...home.querySelectorAll(selector)].map((element) => element.textContent.trim());
	return {
		meters: words('.um-num'),
		ages: [...words('.hmeta'), ...words('.hsampled')].filter((line) => / ago|just now/.test(line)),
		refusal: home.querySelector('.hstate.w-crit')?.textContent.trim() ?? '',
		header: document.querySelector('.status-line')?.textContent.trim() ?? '',
	};
});

function answeringAccounts(now) {
	const dashboard = homeAccounts(now);
	for (const account of dashboard.accounts) {
		const { fetchedAt, sampledAt } = dashboard.accounts[0];
		Object.assign(account, { status: 'ok', message: null, fetchedAt, sampledAt });
	}
	return dashboard;
}

function withOtherNumbers(dashboard) {
	for (const quota of dashboard.accounts.flatMap((account) => account.windows)) {
		if (typeof quota.usedPercent !== 'number') continue;
		quota.usedPercent = quota.usedPercent < 50 ? quota.usedPercent + 31 : quota.usedPercent - 31;
		quota.remainingPercent = 100 - quota.usedPercent;
	}
	return dashboard;
}

async function homeIn(t, { width, height, mobile }, dashboard = homeAccounts(NOW - 90_000), prepare = null) {
	await t.newContext({ viewport: { width, height }, isMobile: mobile, hasTouch: mobile, deviceScaleFactor: 1, serviceWorkers: 'block' });
	await t.page.clock.setFixedTime(new Date(NOW));
	if (prepare) await t.page.addInitScript(prepare);
	await t.app.signIn();
	await t.app.stub('/api/accounts/dashboard', dashboard);
	await t.app.stub('/api/accounts/registry', { providers: [], accounts: [], jobs: [], trash: [] });
	await t.app.stub('/api/claude/desktop-profiles', homeProfiles());
	const reply = nextHomeView(t);
	await t.goto('/app/home?e2e', { settleMs: 300 });
	await t.until('Home is drawn', () => document.querySelectorAll('.home .hrow').length >= 8 && document.querySelectorAll('.hcard').length >= 6, null, { timeout: 60000, hard: true });
	await t.page.waitForTimeout(400);
	return await reply;
}

export const tests = {
	async 'home server view: real account Details opens on a phone'(t) {
		if (t.args.homeDetails !== '1') return notRun(t, 'homeDetails=1');
		await t.newContext({
			viewport: { width: 402, height: 874 }, isMobile: true, hasTouch: true, serviceWorkers: 'block',
		});
		await t.app.open({ page: 'home' });
		const trigger = t.page.getByRole('button', { name: /Cursor.*details/i });
		await trigger.waitFor({ timeout: 30000 });
		const [reply] = await Promise.all([
			t.page.waitForResponse((r) => new URL(r.url()).pathname === '/api/views/details', { timeout: 15000 }),
			trigger.tap(),
		]);
		await t.check('the native Details route serves the selected account',
			reply.status() === 200 && reply.headers()['x-aac-view'] === 'details@1',
			`HTTP ${reply.status()}`, { hard: true });
		const body = await reply.json();
		await t.check('the unavailable provider has no invented readings',
			body.id === 'cursor:usage' && body.state === 'Unavailable' && body.meters.length === 0);
		const panel = t.page.getByRole('dialog').filter({ has: t.page.getByRole('button', { name: 'Close details' }) });
		await panel.waitFor({ timeout: 10000 });
		await t.check('Home Details is visible', (await panel.textContent()).includes('Unavailable'));
		await panel.getByRole('button', { name: 'Close details' }).tap();
		await panel.waitFor({ state: 'hidden', timeout: 10000 });
	},

	async 'home server view: switch'(t) {
		await t.app.open({ page: 'home' });
		const answer = await t.page.evaluate(async () => {
			const get = async (p, headers = {}) => {
				const response = await fetch(p, { headers });
				return { status: response.status, body: await response.json().catch(() => null) };
			};
			const dash = await get('/api/accounts/dashboard');
			const home = await get('/api/views/home', { 'X-AAC-Home-Context': 'x' });
			return { views: dash.body?.server?.views ?? null, status: home.status, body: home.body };
		});
		if (homeOffered(t)) {
			await t.check('on: the dashboard offers Home', JSON.stringify(answer.views) === '["home"]', JSON.stringify(answer.views));
			await t.check('on: the route answers the data and the decline for an unreadable context', answer.status === 200 && answer.body?.schemaVersion === 1 && answer.body.view === null && typeof answer.body.decline === 'string' && answer.body.decline.length > 20, `${answer.status} ${JSON.stringify(answer.body)?.slice(0, 160)}`);
		} else {
			await t.check('off: nothing is offered', answer.views === null, JSON.stringify(answer.views));
			await t.check('off: the route is the unknown-endpoint 404', answer.status === 404 && answer.body?.error === 'API endpoint was not found.', `${answer.status} ${JSON.stringify(answer.body)}`);
		}
	},

	async 'home server view: real wiring'(t) {
		if (!rustHomeOn(t)) { await t.check('switch off: nothing to wire (run with --set rustHome=1 or rustHomeFed=1)', true); return; }
		await t.app.open({ page: 'home' });
		await t.until('the offer is remembered', () => localStorage.getItem('aac.homeServerView') === '1', null, { timeout: 30000, hard: true });
		await t.until('Home is drawn from its first read', () => !!document.querySelector('.route:not([hidden]) .home .hsec'), null, { timeout: 30000, hard: true });
		const reply = nextHomeView(t);
		await t.page.reload();
		const r = await reply;
		await t.check('the real route answers 200 with a Rust view', r.status === 200 && r.body?.view?.version === 3, `${r.status} view=${JSON.stringify(r.body?.view)?.slice(0, 120)}`, { hard: true });
		await t.check('the native view has a SHA-256 ETag', /^W\/"[a-f0-9]{64}"$/.test(r.etag ?? ''), String(r.etag));
		await t.check('the browser sent its proved view context',
			Array.isArray(r.context?.formatProbe) && r.context.formatProbe.length > 0 &&
			Array.isArray(r.context?.zone?.offsets) && r.context.zone.offsets.length > 0);
		await t.until('Home is drawn', () => !!document.querySelector('.route:not([hidden]) .home'), null, { timeout: 30000, hard: true });
		await t.audit('home server view (real wiring)');
	},

	async 'home server view: fixture, desktop and phone'(t) {
		if (!fixtureBuilderOn(t)) { await t.check('the fixture builder runs with --set rustHome=1', true); return; }
		for (const [label, size] of [['desktop 1440', { width: 1440, height: 900, mobile: false }], ['phone 390', { width: 390, height: 844, mobile: true }]]) {
			const r = await homeIn(t, size);
			await t.check(`${label}: the kit's Rust service built the view`, r?.status === 200 && r.body?.view?.version === 3, JSON.stringify(t.app.rustHome()), { hard: true });
			const gravity = r.body.view.sections.find((section) => section.id === 'antigravity');
			await t.equal(`${label}: Home renders only the T3 quota pools`, gravity.columns.map((column) => column.key), ['cli-gemini-5h', 'cli-gemini-weekly', 'cli-3p-5h', 'cli-3p-weekly']);
			const rustDom = await homeDom(t);
			await t.shot(`rust-${label.replace(' ', '-')}`, `Home drawn from the Rust view (${label}, fixture data)`);
			await t.check(`${label}: Home draws the served view`, rustDom.length > 1000, `${rustDom.length} characters`);
			await t.audit(`home server view (fixture ${label})`);
		}
		const stats = t.app.rustHome();
		t.log(`home server view fixture: Rust builder ${JSON.stringify(stats)}`);
		await t.check('the kit\'s Rust service refused nothing it was given', stats.refused === 0 && stats.failed === 0 && stats.noContext === 0, JSON.stringify(stats));
	},

	async 'home server view: agy quota fills only the reported Antigravity cells'(t) {
		if (!fixtureBuilderOn(t)) return;
		const dashboard = homeAccounts(NOW - 90_000);
		const full = dashboard.accounts.find((a) => a.provider === 'antigravity');
		const windows = [
			['gemini-5h', 'Gemini Models · 5-hour', 21, 300],
			['gemini-weekly', 'Gemini Models · Weekly', 32, 10080],
			['3p-5h', 'Claude and GPT models · 5-hour', 43, 300],
			['3p-weekly', 'Claude and GPT models · Weekly', 54, 10080],
		].map(([key, label, usedPercent, windowMinutes]) => ({
			key, label, usedPercent, windowMinutes, remainingPercent: 100 - usedPercent, kind: 'rate_limit', resetAt: null,
		}));
		Object.assign(full, { quotaMethod: 'agy-usage', windows });
		const weekly = { ...full, id: 'antigravity:two', label: 'Weekly fixture', email: null, windows: [windows[1]] };
		dashboard.accounts.push(weekly);
		for (const [width, height, mobile] of [[1440, 900, false], [390, 844, true]]) {
			const reply = await homeIn(t, { width, height, mobile }, dashboard);
			const columns = reply?.body?.view?.sections.find((section) => section.id === 'antigravity')?.columns;
			await t.equal(`${width}: the served labels match the four pools`, columns?.map((c) => c.shortLabel),
				['Gemini 5hr', 'Gemini wk', 'Claude GPT 5hr', 'Claude GPT wk']);
			const reads = (id) => t.page.locator(`.hrow[data-row="${id}"] .um-num`).allTextContents();
			await t.equal(`${width}: the full account draws all four readings`, await reads(full.id), ['21%', '32%', '43%', '54%']);
			await t.equal(`${width}: the weekly account draws only its weekly reading`, await reads(weekly.id), ['32%']);
			await t.equal(`${width}: unreported weekly-account cells stay blank`,
				await t.page.locator(`.hrow[data-row="${weekly.id}"] .hcell-nr`).count(), 0);
		}
	},

	async 'home server view: no generation prepares, a decline refuses, Refresh recovers'(t) {
		if (!fixtureBuilderOn(t)) { await t.check('the fixture builder runs with --set rustHome=1', true); return; }
		const line = 'Home cannot be shown: this browser\'s number or date formats could not be proven. Refresh to try again.';
		for (const [label, size] of [['phone 402', { width: 402, height: 874, mobile: true }], ['desktop 1920', { width: 1920, height: 1080, mobile: false }]]) {
			const r = await homeIn(t, size);
			await t.check(`${label}: the served view is drawn first`, r?.body?.view?.version === 3, JSON.stringify(t.app.rustHome()), { hard: true });
			const served = r.body;
			let answer = { view: null };
			const view = (u) => new URL(u).pathname === '/api/views/home';
			const handler = (route) => route.fulfill({ status: 200, json: { ...served, ...answer } });
			await t.page.route(view, handler);
			try {
				await pressRefresh(t, size.width);
				await t.until(`${label}: Home prepares`, () => !!document.querySelector('.route:not([hidden]) .home .page-splash'), null, { timeout: 15000, hard: true });
				await t.check(`${label}: no generation draws no rows`, await t.page.evaluate(() => document.querySelectorAll('.route:not([hidden]) .home .hrow, .route:not([hidden]) .home .hcard').length) === 0);
				await t.check(`${label}: no generation says no refusal`, await t.page.evaluate(() => !document.querySelector('.route:not([hidden]) .home .hstate.w-crit')));
				answer = { view: null, decline: line };
				await pressRefresh(t, size.width);
				await t.until(`${label}: the refusal is drawn`, () => document.querySelector('.route:not([hidden]) .home .hstate.w-crit')?.textContent.trim() === `Home cannot be shown: this browser's number or date formats could not be proven. Refresh to try again.`, null, { timeout: 15000, hard: true });
				await t.check(`${label}: the refusal is the server's line`,
					await t.page.evaluate(() => document.querySelector('.route:not([hidden]) .home .hstate.w-crit')?.textContent.trim() || '') === line);
				await t.check(`${label}: a refusal draws no rows`, await t.page.evaluate(() => document.querySelectorAll('.route:not([hidden]) .home .hrow, .route:not([hidden]) .home .hcard').length) === 0);
				await t.shot(`refused-${label.replace(' ', '-')}`, `Home drawing the server's refusal (${label})`);
				await t.audit(`home refusal (${label})`);
			} finally {
				await t.page.unroute(view, handler);
			}
			await pressRefresh(t, size.width);
			await t.until(`${label}: Refresh draws the served view again`, () => document.querySelectorAll('.route:not([hidden]) .home .hrow').length >= 8, null, { timeout: 30000, hard: true });
			await t.check(`${label}: the refusal is gone`, await t.page.evaluate(() => !document.querySelector('.route:not([hidden]) .home .hstate.w-crit')));
		}
		const stats = t.app.rustHome();
		t.log(`home server view refusal flow: Rust builder ${JSON.stringify(stats)}`);
		await t.check('home server view refusal flow: the Rust builder refused no Home read and missed no context', stats.refused === 0 && stats.noContext === 0 && stats.failed === 0, JSON.stringify(stats));
	},

	async 'home server view: while Home cannot be answered its rows stay with their true age'(t) {
		if (!fixtureBuilderOn(t)) { await t.check('the fixture builder runs with --set rustHome=1', true); return; }
		const LATER = NOW + 12 * 60_000;
		await homeIn(t, { width: 1440, height: 900, mobile: false }, answeringAccounts(NOW));
		const first = await homeShown(t);
		await t.check('the drawn Home is live', first.header.endsWith('· live'), first.header);
		await t.check('the drawn rows are two minutes old', first.ages.every((age) => /\b2m ago/.test(age)), first.ages.join(' | '));
		const failing = new Set(['/api/views/home']);
		const fails = (u) => failing.has(new URL(u).pathname);
		const refuse = (route) => route.fulfill({ status: 503, json: { error: 'Synthetic unreadable Home.' } });
		await t.app.stub('/api/accounts/dashboard', withOtherNumbers(answeringAccounts(LATER)));
		await t.page.route(fails, refuse);
		try {
			await t.page.clock.setFixedTime(new Date(LATER));
			for (const also of [null, '/api/accounts/dashboard']) {
				const what = also ? 'nothing is answered' : 'only Home is unanswered';
				if (also) failing.add(also);
				await Promise.all([t.page.waitForResponse((r) => fails(r.url())), pressRefresh(t, 1440)]);
				await t.until(`${what}: the header says since when`, () => /\b13m ago/.test(document.querySelector('.status-line')?.textContent ?? ''), null, { timeout: 15000, hard: true });
				const kept = await homeShown(t);
				await t.check(`${what}: the header does not call it live`, kept.header.endsWith('13m ago · old reading'), kept.header);
				await t.equal(`${what}: the drawn numbers stay`, kept.meters, first.meters);
				await t.check(`${what}: every row says its true age`, kept.ages.length === first.ages.length && kept.ages.every((age) => /\b14m ago/.test(age)), kept.ages.join(' | '));
				await t.equal(`${what}: no refusal over the drawn rows`, kept.refusal, '');
			}
			await t.shot('kept-home', 'Home keeping its rows while it cannot be answered: 14 minutes old, header says old reading');
			failing.clear();
			await pressRefresh(t, 1440);
			await t.until('the next reading moves the meters', (before) => {
				const meters = [...document.querySelectorAll('.route:not([hidden]) .home .um-num')].map((m) => m.textContent.trim());
				return meters.length > 0 && meters.join('|') !== before;
			}, first.meters.join('|'), { timeout: 15000, hard: true });
			const next = await homeShown(t);
			await t.check('the next reading is live again', next.header.endsWith('· live'), next.header);
			await t.check('the next reading brings its own ages', next.ages.every((age) => /\b2m ago/.test(age)), next.ages.join(' | '));
		} finally {
			await t.page.unroute(fails, refuse);
		}
		await t.app.provokedRequests([/\/api\/views\/home/, /\/api\/accounts\/dashboard/], 'the synthetic 503');
		await t.noConsoleErrors('console: only the 503', { allow: [/status of 503/] });
	},

	async 'home server view: a kept Home says what the server says of the same reading at that time'(t) {
		if (!fixtureBuilderOn(t)) { await t.check('the fixture builder runs with --set rustHome=1', true); return; }
		const refuse = (route) => route.fulfill({ status: 503, json: { error: 'Synthetic unreadable Home.' } });
		for (const [label, size] of [['desktop 1440', { width: 1440, height: 900, mobile: false }], ['phone 390', { width: 390, height: 844, mobile: true }]]) {
			await homeIn(t, size, answeringAccounts(NOW));
			for (const [span, minutes, passed] of [['10 minutes', 10, false], ['8 hours', 8 * 60, true], ['8 days', 8 * 24 * 60, true]]) {
				await t.page.clock.setFixedTime(new Date(NOW + minutes * 60_000));
				await t.page.route(homePath, refuse);
				try {
					await pressRefresh(t, size.width);
					await headerEnds(t, `${label}, ${span}: Home is kept`, '· old reading');
				} finally {
					await t.page.unroute(homePath, refuse);
				}
				const kept = await homeWords(t);
				if (span === '8 hours') await t.shot(`reset-passed-${label.replace(' ', '-')}`, `A 5-hour reset passed while Home was not answered (${label})`);
				const reply = nextHomeView(t);
				await pressRefresh(t, size.width);
				await headerEnds(t, `${label}, ${span}: Home is answered`, '· live');
				const told = servedWords((await reply).body.view);
				await t.check(`${label}, ${span}: rows and cards are compared`, told.length >= 25, `${told.length} words`);
				await t.equal(`${label}, ${span}: the kept Home says every word the server serves`, told.filter(({ id, word }) => !saysOf(kept, id).includes(word)), []);
				await t.equal(`${label}, ${span}: the answer changes no word`, await homeWords(t), kept);
				const claude = kept.rows.find((row) => row.id === 'claude:max-b').words;
				await t.check(`${label}, ${span}: ${passed ? 'a passed reset has no number' : 'a reading before its reset has its number'}`, passed
					? claude.includes('New reading pending') && !claude.includes('104%') && !claude.includes('over')
					: claude.includes('104%') && !claude.includes('New reading pending'), claude);
			}
		}
		await t.app.provokedRequests([/\/api\/views\/home/], 'the synthetic 503');
		await t.noConsoleErrors('console: only the 503', { allow: [/status of 503/] });
	},

	async 'home server view: rows count their age while an answer is awaited'(t) {
		if (!fixtureBuilderOn(t)) { await t.check('the fixture builder runs with --set rustHome=1', true); return; }
		const HOURS = 8 * 3_600_000;
		for (const [label, asked] of [['a connection that hangs', true], ['a page that wakes', false]]) {
			let release;
			const held = new Promise((resolve) => { release = resolve; });
			let waiting = 0;
			const wait = async (route) => { waiting++; await held; await route.fallback(); };
			await homeIn(t, { width: 1440, height: 900, mobile: false }, answeringAccounts(NOW), keepMinuteTimers);
			await t.page.route(homePath, wait);
			try {
				if (asked) await Promise.all([t.page.waitForRequest((r) => homePath(r.url())), pressRefresh(t, 1440)]);
				const before = await homeShown(t);
				await t.check(`${label}: the drawn rows are two minutes old`, before.ages.length > 0 && before.ages.every((age) => /\b2m ago/.test(age)), before.ages.join(' | '));
				await t.page.clock.setFixedTime(new Date(NOW + HOURS));
				await t.check(`${label}: the page's own minute timers run`, await t.page.evaluate(() => {
					for (const run of window.minuteTimers) run();
					return window.minuteTimers.length > 0;
				}));
				await t.until(`${label}: every row says its true age`, () => {
					const home = document.querySelector('.route:not([hidden]) .home');
					const ages = [...home.querySelectorAll('.hmeta, .hsampled')].map((element) => element.textContent).filter((line) => / ago|just now/.test(line));
					return ages.length > 0 && ages.every((age) => /\b8h 2m ago/.test(age));
				}, null, { timeout: 15000, hard: true });
				await t.check(`${label}: no answer has come`, waiting > 0, `${waiting} asked`);
				const old = await homeWords(t);
				release();
				await headerEnds(t, `${label}: Home is answered`, '· live');
				await t.equal(`${label}: the answer changes no word`, await homeWords(t), old);
			} finally {
				release();
				await t.page.unroute(homePath, wait);
			}
		}
	},

	async 'home server view: an account the dashboard no longer names leaves the kept Home'(t) {
		if (!fixtureBuilderOn(t)) { await t.check('the fixture builder runs with --set rustHome=1', true); return; }
		const gone = 'claude:max-c';
		const drawn = await homeIn(t, { width: 1440, height: 900, mobile: false }, answeringAccounts(NOW));
		await saysServed(t, 'every served number is drawn', drawn.body.view);
		const before = await homeWords(t);
		await t.check('the account is drawn', before.rows.some((row) => row.id === gone));
		const refuse = (route) => route.fulfill({ status: 503, json: { error: 'Synthetic unreadable Home.' } });
		const dashboard = withOtherNumbers(answeringAccounts(NOW));
		dashboard.accounts = dashboard.accounts.filter((account) => account.id !== gone);
		await t.app.stub('/api/accounts/dashboard', dashboard);
		await t.page.route(homePath, refuse);
		try {
			await pressRefresh(t, 1440);
			await headerEnds(t, 'Home is kept', '· old reading');
			await t.until('the removed account leaves', (id) => !document.querySelector(`.home .hrow[data-row="${id}"]`), gone, { timeout: 15000, hard: true });
			const kept = await homeWords(t);
			await t.equal('only the removed account is gone and no other word changes', kept, { ...before, rows: before.rows.filter((row) => row.id !== gone) });
		} finally {
			await t.page.unroute(homePath, refuse);
		}
		await t.app.provokedRequests([/\/api\/views\/home/], 'the synthetic 503');
		await t.noConsoleErrors('console: only the 503', { allow: [/status of 503/] });
	},

	async 'home server view: a first load prepares through one 503 and names one that lasts'(t) {
		if (!fixtureBuilderOn(t)) { await t.check('the fixture builder runs with --set rustHome=1', true); return; }
		const view = (u) => new URL(u).pathname === '/api/views/home';
		const refuse = (route) => route.fulfill({ status: 503, json: { error: 'Synthetic unreadable Home.' } });
		const firstVisit = async (handler) => {
			await t.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1, serviceWorkers: 'block' });
			await t.app.signIn();
			await t.app.stub('/api/accounts/dashboard', homeAccounts(NOW - 90_000));
			await t.app.stub('/api/claude/desktop-profiles', homeProfiles());
			await t.page.route(view, handler);
			await t.goto('/app/home?e2e', { settleMs: 300 });
		};
		const drawn = () => document.querySelectorAll('.route:not([hidden]) .home .hrow').length >= 8;

		let failedOnce = false;
		let release;
		const held = new Promise((resolve) => { release = resolve; });
		const once = async (route) => {
			if (!failedOnce) {
				failedOnce = true;
				await refuse(route);
				return;
			}
			await held;
			await route.fallback();
		};
		try {
			await firstVisit(once);
			await t.until('a first load 503 prepares Home', () => !!document.querySelector('.route:not([hidden]) .home .page-splash'), null, { timeout: 15000, hard: true });
			await t.check('a first load 503 has no empty Home and no refusal', await t.page.evaluate(() => document.querySelectorAll('.route:not([hidden]) .home .hrow, .route:not([hidden]) .home .hcard, .route:not([hidden]) .home .hstate.w-crit').length) === 0);
			release();
			await t.until('the first load comes back by itself', drawn, null, { timeout: 15000, hard: true });
			await t.check('the preparing state is gone', await t.page.evaluate(() => !document.querySelector('.route:not([hidden]) .home .page-splash')));
		} finally {
			release();
			await t.page.unroute(view, once);
		}

		let asked = 0;
		const always = (route) => { asked++; return refuse(route); };
		await firstVisit(always);
		await t.until('a 503 that lasts is named', () => !!document.querySelector('.route:not([hidden]) .home .hstate.w-crit'), null, { timeout: 15000, hard: true });
		const named = await homeShown(t);
		await t.equal('the page says why and that it tries again', named.refusal, 'Home could not be read. Synthetic unreadable Home. It tries again by itself.');
		await t.check('it no longer prepares', await t.page.evaluate(() => !document.querySelector('.route:not([hidden]) .home .page-splash')));
		await t.check('it does not ask without end', asked <= 3, `Home was asked ${asked} times`);
		await t.shot('first-load-unanswered', 'A first load of Home that cannot be answered says why');
		await t.page.unroute(view, always);
		await pressRefresh(t, 1440);
		await t.until('Home is drawn once it is answered', drawn, null, { timeout: 15000, hard: true });
		await t.equal('the reason is gone', (await homeShown(t)).refusal, '');
		await t.app.provokedRequests([/\/api\/views\/home/], 'the synthetic 503');
		await t.noConsoleErrors('console: only the 503', { allow: [/status of 503/] });
	},

	async 'home server view: an account list that cannot be read says so under its own accounts'(t) {
		if (!fixtureBuilderOn(t)) { await t.check('the fixture builder runs with --set rustHome=1', true); return; }
		const problem = 'The Codex account list cannot be read. These accounts come from the last list that could be read.';
		const dashboard = homeAccounts(NOW - 90_000);
		for (const account of dashboard.accounts.filter((a) => a.provider === 'codex')) Object.assign(account, { listProblem: problem, message: problem });
		for (const [label, size] of [['desktop 1440', { width: 1440, height: 900, mobile: false }], ['phone 390', { width: 390, height: 844, mobile: true }]]) {
			await homeIn(t, size, dashboard);
			const feet = await t.page.evaluate(() => [...document.querySelectorAll('.route:not([hidden]) .home .hfoot')].map((foot) => foot.innerText.replace(/\s+/g, ' ').trim()));
			await t.equal(`${label}: only the Codex accounts carry the reason`, feet, [problem]);
			await t.page.locator('.route:not([hidden]) .home .hfoot').scrollIntoViewIfNeeded();
			await t.shot(`list-problem-${label.replace(' ', '-')}`, `Home naming an account list that cannot be read (${label})`);
			await t.audit(`home list problem (${label})`);
		}
	},

	async 'home stub: a context closed mid-stub-fetch is let go and the kit goes on'(t) {
		if (!fixtureBuilderOn(t)) { await t.check('the fixture builder runs with --set rustHome=1', true); return; }
		for (const [label, inputs] of [
			['an input still to read', []],
			['every input stubbed', [['/api/claude/desktop-profiles', homeProfiles()], ['/api/antigravity/profiles', { schemaVersion: 1, hostId: 'ubuntu', profiles: [] }]]],
		]) {
			await t.step(label, async () => {
				const before = t.app.rustHome();
				const release = await parkedHomeRead(t, inputs);
				await release();
				await t.check(`${label}: the closed page's Home read built nothing`, JSON.stringify(t.app.rustHome()) === JSON.stringify(before), JSON.stringify([before, t.app.rustHome()]));
			});
		}
		const r = await homeIn(t, { width: 1440, height: 900, mobile: false });
		const stats = t.app.rustHome();
		t.log(`home stub closed read: Rust builder ${JSON.stringify(stats)}`);
		await t.check('the kit goes on: the next page\'s Home is served', r?.status === 200 && r.body?.view?.version === 3, JSON.stringify(stats));
		await t.check('the closed read and the next page left no refusal', stats.refused === 0 && stats.noContext === 0 && stats.failed === 0, JSON.stringify(stats));
	},
};

async function parkedHomeRead(t, inputs) {
	await t.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1, serviceWorkers: 'block' });
	await t.app.signIn();
	let parked, release;
	const reached = new Promise((resolve) => { parked = resolve; });
	await t.app.stub('/api/accounts/dashboard', { then(resolve) { parked(); release = () => resolve(homeAccounts(NOW - 90_000)); } });
	for (const [apiPath, json] of inputs) await t.app.stub(apiPath, json);
	const asked = t.page.waitForRequest((r) => new URL(r.url()).pathname === '/api/views/home');
	await t.page.goto(new URL('/app/home?e2e', t.run.baseURL).href, { waitUntil: 'commit' });
	await asked;
	await within(10000, reached, 'the home stub never read its dashboard input');
	await t.page.context().close();
	return () => { release(); return new Promise((resolve) => setImmediate(resolve)); };
}

const within = (ms, work, message) => new Promise((resolve, reject) => {
	const timer = setTimeout(() => reject(new Error(message)), ms);
	work.then((value) => { clearTimeout(timer); resolve(value); }, (err) => { clearTimeout(timer); reject(err); });
});

async function pressRefresh(t, width) {
	const idle = () => !document.querySelector('.refresh-btn.refreshing');
	await t.until('the header Refresh has stopped', idle, null, { timeout: 20000, hard: true });
	await t.page.click(width < 900 ? '.topbar .refresh-btn' : '.chrome .refresh-btn');
}
