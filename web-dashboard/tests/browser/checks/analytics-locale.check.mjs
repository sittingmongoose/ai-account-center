import { analyticsFixture } from '../device/analytics-fixture.mjs';
import { analyticsRequestContext } from '../rust-home-builder.mjs';
import { ACCOUNTS as ANALYTICS_ACCOUNTS, DASHBOARD as ANALYTICS_DASHBOARD } from './analytics-page.check.mjs';

const LOCALES = ['en-US', 'de-DE', 'fr-FR'];
const DEFAULT_CLOCKS = {
	'en-US': ['Jan 5, 12:07 AM', '1:07 PM'],
	'de-DE': ['5. Jan., 0:07', '13:07'],
};
const DAY_MS = 86400000;
const NEW_YORK_2026 = [
	[Date.parse('2026-03-08T07:00:00Z'), -240],
	[Date.parse('2026-11-01T06:00:00Z'), -300],
];
const LORD_HOWE_2026 = [
	[Date.parse('2026-04-04T15:00:00Z'), 630],
	[Date.parse('2026-10-03T15:30:00Z'), 660],
];
const EN_US_PROBE = ['-1,234.57', '1.23M', '-$1,234.50', 'Jan 5, 12:07 AM', '1:07 PM', 'Mon, Jan 5, 1:07 PM', 'Jan 5', '_abB'];

const FIXED_NOW = Date.parse('2026-11-30T12:00:00.000Z');
const PINNED_SIZES = {
	trend: { w: 1200, h: 260 },
	daily: { w: 1200, h: 160 },
	heat: { w: 1200, h: 140, cellW: 12 },
	focus: { w: 1200, h: 220 },
};

function pinned(context) {
	if (!context || typeof context !== 'object') return null;
	return JSON.stringify({ ...context, now: FIXED_NOW, sizes: structuredClone(PINNED_SIZES) });
}

async function serveRecording(t, seen) {
	await t.page.route((u) => new URL(u).pathname === '/api/views/analytics', async (r) => {
		const request = r.request();
		const url = new URL(request.url());
		const sent = analyticsRequestContext(request);
		let context = null;
		try { context = JSON.parse(sent); } catch {}
		const payload = analyticsFixture({ range: url.searchParams.get('range') || '7d', accounts: ANALYTICS_ACCOUNTS, now: FIXED_NOW });
		const answer = await t.app.rustAnalytics(payload, pinned(context) ?? sent);
		seen.push({ context, answer });
		if (!answer) {
			await r.fulfill({ status: 503, headers: { 'retry-after': '1' }, json: { error: 'the kit\'s composer refused this answer', code: 'analytics_view_unavailable' } });
			return;
		}
		await r.fulfill({ json: answer });
	});
}

function viewBytes(answer) {
	const view = structuredClone(answer.view);
	if (view?.usage?.head) view.usage.head.read = '';
	return JSON.stringify(view);
}

export const tests = {
	async 'analytics: localized context reaches the public view route'(t) {
		const label = 'Quota\u202fwith\u00a0spaces';
		for (const viewport of [{ width: 402, height: 874 }, { width: 1920, height: 1080 }]) {
			await t.newContext({ viewport, serviceWorkers: 'block' });
			await t.app.signIn();
			await t.app.stub('/api/accounts/dashboard', {
				...ANALYTICS_DASHBOARD,
				accounts: [{ ...ANALYTICS_DASHBOARD.accounts[0], label }],
			});
			const [response] = await Promise.all([
				t.page.waitForResponse((r) => new URL(r.url()).pathname === '/api/views/analytics', { timeout: 30000 }),
				t.goto('/app/analytics?e2e', { settleMs: 300 }),
			]);
			const context = JSON.parse(analyticsRequestContext(response.request()));
			await t.check(`${viewport.width}px: Unicode words crossed the public route`, context.dashboard.accounts[0].label === label);
			await t.check(`${viewport.width}px: the public route served Analytics`, response.status() === 200,
				`HTTP ${response.status()}`, { hard: true });
			const envelope = await response.json();
			await t.check(`${viewport.width}px: the public view has the expected version`, envelope.view.version === 7);
		}
	},
	async 'analytics: a large account dashboard crosses the public route on a phone'(t) {
		await t.newContext({
			viewport: { width: 402, height: 874 }, isMobile: true, hasTouch: true, serviceWorkers: 'block',
		});
		await t.app.signIn();
		const accounts = Array.from({ length: 48 }, (_, index) => ({
			...ANALYTICS_ACCOUNTS[index % ANALYTICS_ACCOUNTS.length],
			id: `fixture-${index}`,
			email: `fixture-${index}@example.invalid`,
		}));
		await t.app.stub('/api/accounts/dashboard', { ...ANALYTICS_DASHBOARD, accounts });
		const isView = (url) => new URL(url).pathname === '/api/views/analytics';
		let rejectedBytes = 0;
		await t.page.route(isView, async (route) => {
			const header = route.request().headers()['x-aac-analytics-context'] ?? '';
			if (header.length >= 16 * 1024) {
				rejectedBytes = header.length;
				await route.abort('connectionclosed');
			} else {
				await route.continue();
			}
		});
		const exchange = Promise.race([
			t.page.waitForResponse((response) => isView(response.url()), { timeout: 30000 }),
			t.page.waitForEvent('requestfailed', { predicate: (request) => isView(request.url()), timeout: 30000 }).then(() => null),
		]);
		await t.goto('/app/analytics?e2e');
		const response = await exchange;
		if (!response) await t.page.getByText('The dashboard did not answer.', { exact: true }).waitFor({ timeout: 5000 });
		await t.check('the first 7D Analytics read answers through the capped transport',
			response?.status() === 200, response ? `HTTP ${response.status()}` : `Network error at ${rejectedBytes} header bytes`, { hard: true });
		const request = response.request();
		const context = analyticsRequestContext(request);
		await t.check('the body carries all 48 accounts and would have exceeded the header cap',
			request.method() === 'POST' && !request.headers()['x-aac-analytics-context']
				&& encodeURIComponent(context).length >= 16 * 1024 && JSON.parse(context).dashboard.accounts.length === 48);
		const envelope = await response.json();
		await t.check('the Rust owner composed the 7D view', envelope.view.version === 7 && envelope.facts.key === '7d');
	},
	async 'analytics: a de-DE and fr-FR browser get the same served view as en-US'(t) {
		const views = new Map();
		const probes = new Map();
		const zones = new Map();
		for (const locale of LOCALES) {
			await t.newContext({ locale, viewport: { width: 1440, height: 900 }, serviceWorkers: 'block' });
			await t.app.signIn();
			await t.app.stub('/api/accounts/dashboard', ANALYTICS_DASHBOARD);
			const seen = [];
			await serveRecording(t, seen);
			await t.goto('/app/analytics?e2e', { settleMs: 300 });
			await t.until(`${locale}: Analytics drawn from its served view`, () => {
				const page = document.querySelector('.ax-page');
				return !!page && page.querySelectorAll('.kpi').length === 5 && !!page.querySelector('.trend-svg path[d^="M"]');
			}, null, { timeout: 60000, hard: true });
			if (DEFAULT_CLOCKS[locale]) {
				const clock = await t.page.evaluate(async () => {
					const wasm = await window.aacWasm.ready;
					return JSON.parse(wasm.exports.homeFormatProbe()).slice(3, 5);
				});
				await t.equal(`${locale}: the Wasm default-locale date and clock`, clock, DEFAULT_CLOCKS[locale]);
			}
			const accepted = seen.filter((s) => s.answer).at(-1) ?? null;
			await t.check(`${locale}: the composer served the view`, !!accepted, seen.length
				? `every read was refused; the frame sent ${JSON.stringify(seen.at(-1)?.context?.probe ?? null)}`
				: 'the frame made no read');
			views.set(locale, accepted?.answer ?? null);
			probes.set(locale, accepted?.context?.probe ?? seen.at(-1)?.context?.probe ?? null);
			zones.set(locale, accepted?.context?.zoneName ?? seen.at(-1)?.context?.zoneName ?? null);
		}
		for (const locale of LOCALES) {
			await t.check(`${locale}: the frame proves the en-US words`, JSON.stringify(probes.get(locale)) === JSON.stringify(EN_US_PROBE), JSON.stringify(probes.get(locale)));
			await t.check(`${locale}: the zone name is the en-US one`, zones.get(locale) === zones.get('en-US'), `${JSON.stringify(zones.get(locale))} vs ${JSON.stringify(zones.get('en-US'))}`);
		}
		const enUs = views.get('en-US') ? viewBytes(views.get('en-US')) : null;
		for (const locale of ['de-DE', 'fr-FR']) {
			const bytes = views.get(locale) ? viewBytes(views.get(locale)) : null;
			const at = bytes && enUs ? [...bytes].findIndex((c, i) => c !== enUs[i]) : -1;
			const around = (text) => (text ? JSON.stringify(text.slice(Math.max(0, at - 60), at + 60)) : '');
			await t.check(`${locale}: the view bytes are the en-US view's`, !!bytes && bytes === enUs,
				!bytes ? 'no served view' : !enUs ? 'no en-US view to compare' : `first difference at ${at}: ${around(bytes)} vs ${around(enUs)}`);
		}
	},
	async 'analytics: the browser supplies the exact display zone labels and offsets'(t) {
		const cases = [
			{ zone: 'America/New_York', date: '2026-11-01T05:30:00Z', name: 'EDT', minutes: -240, transitions: NEW_YORK_2026 },
			{ zone: 'America/New_York', date: '2026-11-01T06:30:00Z', name: 'EST', minutes: -300, transitions: NEW_YORK_2026 },
			{ zone: 'UTC', name: 'UTC', minutes: 0 },
			{ zone: 'Asia/Kolkata', name: 'GMT+5:30', minutes: 330 },
			{ zone: 'Australia/Lord_Howe', name: 'GMT+10:30', minutes: 630, transitions: LORD_HOWE_2026 },
			{ zone: 'Mars/Olympus', name: 'EDT', minutes: -240, transitions: NEW_YORK_2026 },
		];
		for (const { zone, date = '2026-06-01T12:00:00Z', name, minutes, transitions } of cases) {
			const now = Date.parse(date);
			await t.step(`${zone} at ${date}`, async () => {
				await t.newContext({
					locale: 'de-DE', timezoneId: 'Pacific/Honolulu', viewport: { width: 1440, height: 900 },
					serviceWorkers: 'block',
				});
				await t.page.addInitScript((fixedTime) => {
					window.Date = new Proxy(Date, {
						apply: (NativeDate) => new NativeDate(fixedTime).toString(),
						construct: (NativeDate, args, target) => Reflect.construct(NativeDate, args.length ? args : [fixedTime], target),
						get: (NativeDate, property, receiver) => property === 'now' ? () => fixedTime : Reflect.get(NativeDate, property, receiver),
					});
				}, now);
				await t.app.signIn();
				await t.app.stub('/api/accounts/dashboard', ANALYTICS_DASHBOARD);
				await t.app.stub('/api/accounts/preferences', { timeZone: zone });
				const seen = [];
				await serveRecording(t, seen);
				await t.goto('/app/analytics?e2e');
				await t.until('the served Analytics view is drawn', () => document.querySelectorAll('.ax-page .kpi').length === 5,
					null, { timeout: 30000, hard: true });
				const timer = await t.page.evaluate(() => {
					const handle = setTimeout(() => {}, 10000);
					clearTimeout(handle);
					return handle;
				});
				await t.check('the browser timer handle fits the Wasm binding', timer === (timer | 0), String(timer));
				const context = seen.find((entry) => entry.answer)?.context;
				await t.equal('the context uses the fixed clock', context?.now, now);
				await t.equal('short display zone label', context?.zoneName, name);
				const day = Math.floor(now / DAY_MS) * DAY_MS;
				const from = day - 3700 * DAY_MS;
				const to = day + 400 * DAY_MS;
				const offsets = context?.zone?.offsets ?? [];
				await t.equal('offset window bounds', [context?.zone?.from, context?.zone?.to], [from, to]);
				if (transitions) {
					const first2026 = Date.UTC(2026, 0, 1);
					const first2027 = Date.UTC(2027, 0, 1);
					await t.equal('exact 2026 offset transitions',
						offsets.filter(([at]) => at >= first2026 && at < first2027), transitions);
					await t.equal('offset at the fixed clock', offsets.findLast(([at]) => at <= now)?.[1], minutes);
				} else {
					await t.equal('constant offset for the entire window', offsets, [[from, minutes]]);
				}
			});
		}
	},
};
