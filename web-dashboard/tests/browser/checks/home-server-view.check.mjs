// Home draws exactly the native route's view. The fixtures build their views with the same Rust service.
import { homeAccounts, homeProfiles } from '../home-fixture.mjs';

const NOW = Math.floor(Date.now() / 60_000) * 60_000;

/** The fixture renderer is on unless `--set rustHome=0` (the config's own rule). */
const rustHomeOn = (t) => t.args.rustHome !== '0';
/**
 * Whether the server under test offers Home. Every run boots the native launcher (`cut = true` in
 * browser-check.config.mjs since b30b40a19 deleted the JS front door), and that launcher offers Home
 * unless the config is told otherwise: `--set homeView=off` is the one boot that does not.
 */
const homeOffered = (t) => t.args.homeView !== 'off';
const fixtureBuilderOn = (t) => t.args.rustHome !== '0';

/** The next answer of GET /api/views/home, with the context header the page sent. */
function nextHomeView(t) {
	return t.page.waitForResponse((r) => new URL(r.url()).pathname === '/api/views/home', { timeout: 60000 }).then(async (r) => ({
		status: r.status(),
		etag: r.headers().etag ?? null,
		body: await r.json().catch(() => null),
		context: (() => { try { return JSON.parse(decodeURIComponent(r.request().headers()['x-aac-home-context'] || '')); } catch { return null; } })(),
	}));
}

/** The drawn Home, for a draw-to-draw comparison. */
const homeDom = (t) => t.page.evaluate(() => document.querySelector('.route:not([hidden]) .home')?.outerHTML ?? '');

async function homeIn(t, { width, height, mobile }) {
	await t.newContext({ viewport: { width, height }, isMobile: mobile, hasTouch: mobile, deviceScaleFactor: 1, serviceWorkers: 'block' });
	await t.page.clock.setFixedTime(new Date(NOW));
	await t.app.signIn();
	// the kit's stub offers the view and builds it with the kit's Rust service (`--set rustHome=1`)
	await t.app.stub('/api/accounts/dashboard', homeAccounts(NOW - 90_000));
	await t.app.stub('/api/claude/desktop-profiles', homeProfiles());
	const reply = nextHomeView(t);
	await t.goto('/app/home?e2e', { settleMs: 300 });
	await t.until('Home is drawn', () => document.querySelectorAll('.home .hrow').length >= 8 && document.querySelectorAll('.hcard').length >= 6, null, { timeout: 60000, hard: true });
	await t.page.waitForTimeout(400);
	return await reply;
}

export const tests = {
	async 'home server view: real account Details opens on a phone'(t) {
		if (t.args.homeDetails !== '1') return;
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
		// asked from here with the page's session, not from the page: a 404 there is a console error by design
		const cookie = (await t.page.context().cookies(t.run.baseURL)).map((c) => `${c.name}=${c.value}`).join('; ');
		const get = (p, headers = {}) => fetch(new URL(p, t.run.baseURL), { headers: { cookie, ...headers } });
		const dash = await (await get('/api/accounts/dashboard')).json();
		const home = await get('/api/views/home', { 'X-AAC-Home-Context': 'x' });
		const answer = { views: dash.server?.views ?? null, status: home.status, body: await home.json().catch(() => null) };
		if (homeOffered(t)) {
			await t.check('on: the dashboard offers Home', JSON.stringify(answer.views) === '["home"]', JSON.stringify(answer.views));
			// an unreadable context still answers the data, with no view and the reason the service named
			await t.check('on: the route answers the data and the decline for an unreadable context', answer.status === 200 && answer.body?.schemaVersion === 1 && answer.body.view === null && typeof answer.body.decline === 'string' && answer.body.decline.length > 20, `${answer.status} ${JSON.stringify(answer.body)?.slice(0, 160)}`);
		} else {
			await t.check('off: nothing is offered', answer.views === null, JSON.stringify(answer.views));
			await t.check('off: the route is the unknown-endpoint 404', answer.status === 404 && answer.body?.error === 'API endpoint was not found.', `${answer.status} ${JSON.stringify(answer.body)}`);
		}
	},

	async 'home server view: real wiring'(t) {
		if (!rustHomeOn(t)) { await t.check('switch off: nothing to wire (run with --set rustHome=1 or rustHomeFed=1)', true); return; }
		await t.app.open({ page: 'home' });
		// the first load learned the offer; a reload's first read asks the real front door, which asks the real Rust service
		await t.until('the offer is remembered', () => localStorage.getItem('aac.homeServerView') === '1', null, { timeout: 30000, hard: true });
		// the first read has answered (its sections are drawn), so the reload cuts no request off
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
		await t.check('the kit\'s Rust service refused nothing it was given', stats.refused === 0 && stats.failed === 0 && stats.noContext === 0, JSON.stringify(stats));
	},

	// The page composes no Home: when the served answer has no view, Home draws either the preparing state (nothing
	// to compose from yet) or the server's own refusal line, and the header's Refresh draws the next view. Both edges
	// at the phone and the desktop size the release pins.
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
				// No generation, no reason: the answer has nothing to compose from, so Home prepares (its page splash).
				await pressRefresh(t, size.width);
				await t.until(`${label}: Home prepares`, () => !!document.querySelector('.route:not([hidden]) .home .page-splash'), null, { timeout: 15000, hard: true });
				await t.check(`${label}: no generation draws no rows`, await t.page.evaluate(() => document.querySelectorAll('.route:not([hidden]) .home .hrow, .route:not([hidden]) .home .hcard').length) === 0);
				await t.check(`${label}: no generation says no refusal`, await t.page.evaluate(() => !document.querySelector('.route:not([hidden]) .home .hstate.w-crit')));
				// A decline: the server's own sentence, in place of the view, and still no rows.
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
			// Refresh from the refusal: the served view comes back.
			await pressRefresh(t, size.width);
			await t.until(`${label}: Refresh draws the served view again`, () => document.querySelectorAll('.route:not([hidden]) .home .hrow').length >= 8, null, { timeout: 30000, hard: true });
			await t.check(`${label}: the refusal is gone`, await t.page.evaluate(() => !document.querySelector('.route:not([hidden]) .home .hstate.w-crit')));
		}
	},
};

/** The header's Refresh for this width (the phone's top bar below 900 px, the desktop chrome above it). A press
 * while the button still turns sends nothing, so this waits for the previous refresh to finish first. */
async function pressRefresh(t, width) {
	const idle = () => !document.querySelector('.refresh-btn.refreshing');
	await t.until('the header Refresh has stopped', idle, null, { timeout: 20000, hard: true });
	await t.page.click(width < 900 ? '.topbar .refresh-btn' : '.chrome .refresh-btn');
}
