// The native Analytics page in the app frame (PLAN step 7, web-dashboard/leptos/src/analytics/): the frame reads its own
// data (the runtime's analytics controller, no Slint dashboard), keeps the page state and builds the view with bridge.js's
// builders (ANALYTICS_VIEW_VERSION 7); the page draws it and sends its action kinds back. These check every block is drawn from made-up data
// (../device/analytics-fixture.mjs), that the controls reach bridge.js and come back drawn, that the charts' labels
// never overlap (DOM measurement), and the layout in each format with no sideways scroll.
import { checkRecordedRequestFailures, recordRequestFailures } from '../request-failures.mjs';
import { analyticsRequestContext } from '../rust-home-builder.mjs';
import { analyticsFixture } from '../device/analytics-fixture.mjs';
import { dashboard as richDashboard } from '../accounts-fixture.mjs';

const at = (minutes) => new Date(Date.now() + minutes * 60_000).toISOString();

/** A pop's open transition starts at opacity 0: wait for it to be fully painted before clicking in. */
const painted = (t, selector, label) =>
	t.until(label, (s) => {
		const e = document.querySelector(s);
		if (!e) return false;
		let value = 1;
		for (let n = e; n; n = n.parentElement) value *= parseFloat(getComputedStyle(n).opacity);
		return value >= 1;
	}, selector, { timeout: 5000 });
const quota = (key, label, used, minutes, reset) => ({ key, label, usedPercent: used, remainingPercent: 100 - used, resetAt: at(reset), windowMinutes: minutes });
const account = (id, provider, email, plan, windows, extra = {}) => ({
	id, provider, providerLabel: provider, label: email, email, plan, platform: 'ubuntu', host: 'ubuntu', source: 'fixture', status: 'ok', message: null,
	fetchedAt: at(-2), sampledAt: at(-2), isActive: false, hidden: false, trayHidden: false, windows, capabilities: {}, signInNeeded: [], ...extra,
});
export const ACCOUNTS = [
	account('claude-1', 'claude', 'a.very.long.example.name@example.invalid', 'pro', [quota('five_hour', 'Five-hour usage', 9, 300, 160), quota('seven_day', 'Weekly usage', 93, 10080, 3500)]),
	account('claude-2', 'claude', 'second.claude.account@example.invalid', 'max', [quota('five_hour', 'Five-hour usage', 100, 300, 210), quota('seven_day', 'Weekly usage', 7, 10080, 9000)]),
	account('codex-1', 'codex', 'codex.primary.workspace@example.invalid', 'pro', [quota('five_hour', '5h', 55, 300, 130), quota('seven_day', 'week', 44, 10080, 2300)], { isActive: true }),
	account('codex-2', 'codex', 'codex.second@example.invalid', 'plus', [quota('five_hour', '5h', 12, 300, 250), quota('seven_day', 'week', 31, 10080, 7000)]),
	account('zai-1', 'zai', 'zai.coding.plan.example@example.invalid', 'pro', [quota('five_hour', 'Five-hour usage', 27, 300, 120)]),
];
export const DASHBOARD = { schemaVersion: 1, updatedAt: at(-1), accounts: ACCOUNTS, providers: [], settings: { refreshIntervalSeconds: 60, hiddenProviders: [], hiddenAccountIds: [], trayHiddenProviders: [] } };

const FORMATS = [
	{ name: 'desktop-1024', width: 1024, height: 800, safe: '0,0,0,0', mobile: false },
	{ name: 'desktop-1440', width: 1440, height: 900, safe: '0,0,0,0', mobile: false },
	{ name: 'desktop-2560', width: 2560, height: 1300, safe: '0,0,0,0', mobile: false },
	{ name: 'iphone', width: 402, height: 812, safe: '0,0,34,0', mobile: true },
	{ name: 'duo-folded', width: 466, height: 678, safe: '0,84,34,0', mobile: true },
	{ name: 'duo-open-upright', width: 669, height: 869, safe: '0,0,34,0', mobile: true },
	{ name: 'duo-folded-turned', width: 678, height: 466, safe: '0,84,34,0', mobile: true },
	{ name: 'duo-landscape', width: 951, height: 669, safe: '0,84,34,0', mobile: true },
];

/**
 * The served view for a made-up answer: the kit's own Rust composer (GET /api/views/analytics's private fixture read),
 * exactly as the product's route composes it. A view the composer refuses is the route's own retryable 503, never a
 * blank page.
 */
export async function serveView(t, payloadFor) {
	await t.page.route((u) => new URL(u).pathname === '/api/views/analytics', async (r) => {
		const request = r.request();
		const payload = await payloadFor(new URL(request.url()), request);
		const answer = await t.app.rustAnalytics(payload, analyticsRequestContext(request));
		if (!answer) {
			await r.fulfill({ status: 503, headers: { 'retry-after': '1' }, json: { error: 'the kit\'s composer refused this answer', code: 'analytics_view_unavailable' } });
			return;
		}
		await r.fulfill({ json: answer });
	});
}

async function stubData(t, { keptDays = 120, gapAll = false } = {}) {
	await t.app.stub('/api/accounts/dashboard', DASHBOARD);
	await serveView(t, (url) => {
		const range = url.searchParams.get('range') || '7d';
		const days = url.searchParams.get('from') ? { from: url.searchParams.get('from'), to: url.searchParams.get('to') } : null;
		return analyticsFixture({ range, days, accounts: ACCOUNTS, keptDays, gapAll });
	});
}

/** The Analytics tab drawn natively, with its first view. */
async function openAnalytics(t, safe = '') {
	await t.goto(`/app/analytics?e2e${safe ? `&safe=${safe}` : ''}`, { settleMs: 300 });
	await t.until('the frame is drawn, signed in', () => !!document.querySelector('.shell') && !document.querySelector('.signin-page') && !document.querySelector('.boot-splash'), null, { timeout: 30000, hard: true });
	await t.until('Analytics drawn from its view', () => {
		const page = document.querySelector('.ax-page');
		return !!page && page.querySelectorAll('.kpi').length === 5 && !!page.querySelector('.trend-svg path[d^="M"]') && page.querySelectorAll('.qh-group').length > 0;
	}, null, { timeout: 60000, hard: true });
	// The page reports its chart boxes after it draws; the charts (and their labels) are composed for those pixels.
	// Measuring before that answer lands reads a view laid out for other boxes, so wait for the two to agree.
	await t.until('the view is composed for the boxes the page reported', () => {
		const s = window.aacFrameAnalytics?.state?.();
		return !!s && s.hasPayload && !!s.composedSizes && JSON.stringify(s.composedSizes) === JSON.stringify(s.sizes);
	}, null, { timeout: 30000, hard: true });
}

/** Text boxes that overlap inside each chart (SVG and HTML labels), measured in the DOM. */
async function overlaps(t) {
	return t.page.evaluate(() => {
		const groups = {
			trend: '.trend-card svg.axes text',
			donut: '.donut-svg text',
			focus: '.focus-box svg text',
			heat: '.heat-grid .hh',
			daily: '.daily-box .db-l, .daily-box .dy .ax-t',
			quota: '.qh-ticks .cap',
			heads: '.sl-head .cap, .sp-head .cap, .rw-head .cap, .cbm-cols .cap, .qh-colhead > .cap, .pick-head .cap, .cal-wd',
		};
		const out = [];
		for (const [name, sel] of Object.entries(groups)) {
			const boxes = [...document.querySelectorAll(sel)]
				.filter((el) => el.textContent.trim() && getComputedStyle(el).visibility !== 'hidden')
				// the text's own extent, not its box (a grid cell's box spans its column)
				.map((el) => { const range = document.createRange(); range.selectNodeContents(el); return { text: el.textContent.trim(), r: range.getBoundingClientRect() }; })
				.filter((b) => b.r.width > 0);
			for (let i = 0; i < boxes.length; i++) for (let j = i + 1; j < boxes.length; j++) {
				const a = boxes[i].r, b = boxes[j].r;
				const x = Math.min(a.right, b.right) - Math.max(a.left, b.left);
				const y = Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top);
				if (x > 0.5 && y > 0.5) out.push(`${name}: "${boxes[i].text}" overlaps "${boxes[j].text}"`);
			}
		}
		return out;
	});
}

// the frame's controller keeps the last view it built (?e2e)
const viewState = (t) => t.page.evaluate(() => window.__aacLastAnalytics?.state ?? null);

/** The fixture while a scan runs on every computer: half the tools still scanning, the remote scans out. */
const scanningEverywhere = (range) => {
	const answer = analyticsFixture({ range, accounts: ACCOUNTS });
	(answer.activity.sources || []).forEach((source, i) => { if (source.tool !== 'cursor' && i % 2 === 0) source.state = 'scanning'; });
	answer.activity.refreshing = true;
	answer.activity.refreshingRemote = ['mac', 'windows', 'nas1'];
	return answer;
};

/** The fixture with every source settled (none still scanning), so current numbers carry no updating words. */
const settled = (range) => {
	const answer = analyticsFixture({ range, accounts: ACCOUNTS });
	for (const source of answer.activity.sources || []) if (source.state === 'scanning') source.state = 'ok';
	return answer;
};

async function stubSettled(t) {
	await t.app.stub('/api/accounts/dashboard', DASHBOARD);
	await serveView(t, (url) => settled(url.searchParams.get('range') || '7d'));
}

/**
 * Holds the page's data reads (analytics, dashboard, preferences) until `release()`, so a visit
 * can be checked before any of them has answered. Returns the release and how many reads are held.
 */
async function holdData(t, answer = settled) {
	let release;
	const gate = new Promise((resolve) => { release = resolve; });
	const held = { count: 0, answered: 0 };
	const data = new Set(['/api/views/analytics', '/api/accounts/dashboard', '/api/accounts/preferences']);
	await t.page.route((u) => data.has(new URL(u).pathname), async (r) => {
		held.count++;
		await gate;
		held.answered++;
		const url = new URL(r.request().url());
		if (url.pathname === '/api/views/analytics') {
			const view = await t.app.rustAnalytics(answer(url.searchParams.get('range') || '7d'), analyticsRequestContext(r.request()));
			return view
				? r.fulfill({ json: view })
				: r.fulfill({ status: 503, headers: { 'retry-after': '1' }, json: { error: 'the kit\'s composer refused this answer', code: 'analytics_view_unavailable' } });
		}
		if (url.pathname === '/api/accounts/dashboard') return r.fulfill({ json: DASHBOARD });
		return r.fulfill({ json: { timeZone: 'UTC' } });
	});
	return { release: () => release(), held };
}

/** What the page shows about its numbers being current: the updating strip, and whether the numbers are dimmed. */
const freshness = () => {
	const strip = document.querySelector('.ax-fresh');
	const page = document.querySelector('.ax-page');
	return {
		kpis: document.querySelectorAll('.ax-page .kpi').length,
		values: [...document.querySelectorAll('.ax-page .kpi-val')].map((e) => e.textContent.trim()),
		strip: strip ? strip.textContent.trim() : null,
		tip: strip?.dataset.tip ?? null,
		// one line: the note is no taller than one line of its text, and the strip ends inside the window
		noteLines: (() => { const n = strip?.querySelector('.ax-fresh-note'); if (!n) return 0; return Math.round(n.getBoundingClientRect().height / parseFloat(getComputedStyle(n).lineHeight || '16')); })(),
		stripRight: strip ? Math.round(strip.getBoundingClientRect().right) : 0,
		width: innerWidth,
		state: strip?.dataset.state ?? null,
		stale: !!page?.classList.contains('ax-stale'),
		stripHeight: strip ? Math.round(strip.getBoundingClientRect().height) : 0,
		sideways: document.scrollingElement.scrollWidth > document.scrollingElement.clientWidth + 1,
		loading: !!document.querySelector('.ax-loading'),
	};
};

export const tests = {
	async 'analytics: the signed-in browser can read the native endpoint'(t) {
		// The kit always boots the native launcher, so this runs every time (B-3: it used to wait for
		// a --set cut=1 that the config read nowhere, so it never ran).
		await t.app.open({ page: 'analytics' });
		const reply = await t.page.evaluate(async () => {
			const response = await fetch('/api/accounts/analytics?platform=mac&range=7d&tz=UTC');
			const body = await response.json();
			return { status: response.status, cache: response.headers.get('cache-control'), body };
		});
		await t.check('the native endpoint answers from a signed-in page', reply.status === 200, JSON.stringify(reply.body));
		await t.check('the reply carries the requested range and zone', reply.body.range?.preset === '7d' && reply.body.range?.tz === 'UTC');
		await t.check('the reply is private', reply.cache === 'no-store');
		await t.check('the empty isolated activity fixture has unknown attribution', reply.body.activity?.accountAttribution === 'unavailable');
	},

	async 'analytics model donut: the ring fills the space above its legend'(t) {
		const layouts = [
			{ name: 'desktop', width: 1760, height: 1080 },
			{ name: 'iPhone 17 Pro', width: 402, height: 874, mobile: true, safe: '0,0,34,0' },
			{ name: 'Duo folded', width: 466, height: 678, mobile: true, screen: { width: 466, height: 678 }, safe: '0,84,34,0' },
		];
		for (const f of layouts) {
			await t.newContext({
				viewport: { width: f.width, height: f.height }, screen: f.screen,
				isMobile: !!f.mobile, hasTouch: !!f.mobile, deviceScaleFactor: 1, serviceWorkers: 'block',
			});
			await t.app.signIn();
			await stubData(t);
			await openAnalytics(t, f.safe);
			const card = t.page.locator('.donut-card');
			const total = card.locator('.donut-centre b');
			await card.locator('.donut-svg .arcs path').first().waitFor();
			await t.page.evaluate(() => document.fonts.ready.then(() => true));
			await card.evaluate((el) => {
				el.scrollIntoView({ block: 'start' });
				window.scrollBy(0, -80);
			});
			const measure = () => card.evaluate((el) => {
				const cardBounds = el.getBoundingClientRect();
				const svg = el.querySelector('.donut-svg');
				const drawing = svg.getBoundingClientRect();
				const legend = el.querySelector('.donut-legend').getBoundingClientRect();
				const ring = svg.querySelector('circle');
				const labels = [...svg.querySelectorAll('.d-labels text')];
				const centre = el.querySelector('.donut-centre b');
				const centreText = document.createRange();
				centreText.selectNodeContents(centre);
				const total = centreText.getBoundingClientRect();
				const clippedLabels = labels.filter((label) => {
					const bounds = label.getBoundingClientRect();
					return bounds.left < drawing.left - 0.5 || bounds.right > drawing.right + 0.5
						|| bounds.top < drawing.top - 0.5 || bounds.bottom > drawing.bottom + 0.5;
				}).map((label) => label.textContent);
				return {
					above: drawing.bottom <= legend.top,
					ringShare: (+ring.getAttribute('r') * 2 + +ring.getAttribute('stroke-width')) / cardBounds.width,
					inside: cardBounds.left >= 0 && cardBounds.right <= document.documentElement.clientWidth
						&& drawing.left >= cardBounds.left && drawing.right <= cardBounds.right
						&& legend.left >= cardBounds.left && legend.right <= cardBounds.right
						&& el.scrollWidth <= el.clientWidth + 1,
					labels: labels.length,
					clippedLabels,
					totalFits: total.width > 0 && total.width <= centre.clientWidth + 1,
				};
			});
			const assertLayout = async (mode) => {
				const info = await measure();
				await t.check(`${f.name} ${mode}: donut sits above the legend`, info.above, JSON.stringify(info));
				if (f.mobile) {
					await t.check(`${f.name} ${mode}: chart and legend fit, with percentage labels and total intact`,
						info.inside && info.labels > 0 && !info.clippedLabels.length && info.totalFits, JSON.stringify(info));
				} else {
					await t.check(`${f.name} ${mode}: visible ring is at least 60% of the card width`, info.ringShare >= 0.6, JSON.stringify(info));
				}
			};
			const tokens = await total.textContent();
			await assertLayout('Tokens');
			if (!f.mobile) await t.shot('analytics-model-usage', 'The Model usage donut and its legend at desktop width');
			await card.locator('.seg button:has-text("Cost")').click();
			await t.until('the center total switches to cost', () => document.querySelector('.donut-centre b')?.textContent.startsWith('$'));
			await t.check(`${f.name}: Tokens and Cost show different totals`, !!tokens && tokens !== await total.textContent());
			await assertLayout('Cost');
		}
	},

	async 'analytics scope disclosure stays open through a refresh'(t) {
		await t.viewport(1440, 900);
		await stubData(t);
		await t.app.signIn();
		await openAnalytics(t);
		const scope = t.page.getByRole('button', { name: 'What this page covers' });
		await scope.click();
		await t.page.evaluate(() => { window.__beforeAnalyticsRefresh = window.__aacLastAnalytics; });
		await t.page.getByRole('button', { name: 'Refresh', exact: true }).click();
		await t.page.waitForFunction(() => window.__aacLastAnalytics !== window.__beforeAnalyticsRefresh);
		await t.equal('the scope button remains expanded', await scope.getAttribute('aria-expanded'), 'true');
		await t.check('its scope list remains visible', await t.page.locator('.ax-page .scope-lines').isVisible());
	},

	async 'analytics: a second open shows the kept numbers before any data read answers, says so, then shows current ones'(t) {
		await t.newContext({ viewport: { width: 1440, height: 900 }, serviceWorkers: 'block' });
		await t.app.signIn();
		await stubSettled(t);
		await openAnalytics(t);
		const first = await t.page.evaluate(freshness);
		await t.check('the first open draws current numbers with no strip', first.kpis === 5 && !first.stale && first.strip === null, JSON.stringify(first));
		await t.until('the numbers are kept in this browser', () => !!localStorage.getItem('aac.analytics.saved.v1'), null, { timeout: 10000, hard: true });

		// the second open: every data read is held, so anything drawn comes from what this browser kept
		const { release, held } = await holdData(t);
		const started = Date.now();
		await t.goto('/app/analytics?e2e', { settleMs: 0 });
		await t.until('the kept numbers are drawn', () => document.querySelectorAll('.ax-page .kpi').length === 5 && !!document.querySelector('.ax-fresh'), null, { timeout: 30000, hard: true });
		const shownAfterMs = Date.now() - started;
		const before = await t.page.evaluate(freshness);
		await t.equal('no data read has answered yet', held.answered, 0);
		await t.check(`the data reads are out and held (${held.count})`, held.count >= 1);
		await t.check(`drawn without the loading placeholders (${shownAfterMs} ms after the open)`, !before.loading);
		await t.check(`the strip says the numbers are older and being updated: "${before.strip}"`, /^Updating · data from /.test(before.strip ?? '') && before.state === 'updating');
		await t.check(`its tip says it in full: "${before.tip}"`, /The numbers shown are from .*; newer ones are on their way\./.test(before.tip ?? ''));
		await t.check('the kept numbers are dimmed, never shown as current', before.stale);
		await t.equal('they are the numbers the first open showed', before.values, first.values);
		await t.crop('analytics-kept', await t.page.evaluate(() => { const r = document.querySelector('.ax-fresh').getBoundingClientRect(); return { x: 0, y: Math.max(0, r.y - 80), width: 1440, height: r.height + 260 }; }), 'second open: kept numbers dimmed under the updating strip');

		release();
		await t.until('current numbers land and the strip goes away', () => !document.querySelector('.ax-fresh') && !document.querySelector('.ax-page.ax-stale'), null, { timeout: 15000, hard: true });
		const after = await t.page.evaluate(freshness);
		await t.check('current numbers are drawn', after.kpis === 5 && !after.stale);
	},

	async 'analytics: the updating strip stays one compact line on a phone and a folded Duo'(t) {
		for (const f of FORMATS.filter((x) => ['iphone', 'duo-folded'].includes(x.name))) {
			await t.step(f.name, async () => {
				await t.newContext({ viewport: { width: f.width, height: f.height }, isMobile: true, hasTouch: true, serviceWorkers: 'block' });
				await t.app.signIn();
				await stubSettled(t);
				await openAnalytics(t, f.safe);
				await t.until('kept', () => !!localStorage.getItem('aac.analytics.saved.v1'), null, { timeout: 10000, hard: true });
				// the next answers come from a scan running on every computer: the longest progress words
				const { release } = await holdData(t, scanningEverywhere);
				await t.goto(`/app/analytics?e2e&safe=${f.safe}`, { settleMs: 0 });
				await t.until('the kept numbers under the strip', () => document.querySelectorAll('.ax-page .kpi').length === 5 && !!document.querySelector('.ax-fresh'), null, { timeout: 30000, hard: true });
				const kept = await t.page.evaluate(freshness);
				await t.check(`kept numbers: one line, ${kept.stripHeight} px: "${kept.strip}"`, kept.noteLines === 1 && kept.stripHeight > 0 && kept.stripHeight <= 30 && kept.stripRight <= kept.width && !kept.sideways, JSON.stringify(kept));
				await t.crop(`analytics-kept-${f.name}`, await t.page.evaluate(() => { const r = document.querySelector('.ax-fresh').getBoundingClientRect(); return { x: 0, y: Math.max(0, r.y - 60), width: innerWidth, height: Math.min(innerHeight - Math.max(0, r.y - 60), r.height + 240) }; }), `${f.name}: kept numbers under the updating strip`);
				release();
				await t.until('current numbers while the scan runs: the progress in short', () => /^Updating · \d+ of \d+ tools/.test(document.querySelector('.ax-fresh')?.textContent.trim() ?? '') && !document.querySelector('.ax-page.ax-stale'), null, { timeout: 15000, hard: true });
				const scan = await t.page.evaluate(freshness);
				await t.check(`scan progress: one line, ${scan.stripHeight} px: "${scan.strip}"`, scan.noteLines === 1 && scan.stripHeight <= 30 && scan.stripRight <= scan.width && !scan.sideways, JSON.stringify(scan));
				await t.check(`its tip holds the full scan words: "${scan.tip}"`, /^Updating: new log lines are being read\./.test(scan.tip ?? ''));
				await t.crop(`analytics-scan-${f.name}`, await t.page.evaluate(() => { const r = document.querySelector('.ax-fresh').getBoundingClientRect(); return { x: 0, y: Math.max(0, r.y - 20), width: innerWidth, height: r.height + 40 }; }), `${f.name}: the strip with the scan's progress, one line`);
			});
		}
	},

	// The controller is in the runtime (J-02a): no module load can land late. A session that ended stops only its own
	// controller; the next session's runs and is shown (review L4).
	async "analytics: a session that ended never stops the next session's page"(t) {
		await t.newContext({ viewport: { width: 1440, height: 900 }, serviceWorkers: 'block' });
		await t.app.signIn();
		await stubData(t);
		// Hold the first view read so sign-out cancels that specific request regardless of fixture speed.
		let release;
		const gate = new Promise((resolve) => { release = resolve; });
		const isView = (url) => new URL(url).pathname === '/api/views/analytics';
		await t.page.route(isView, async (route) => {
			await gate;
			await route.fallback();
		}, { times: 1 });
		try {
			const [firstRead] = await Promise.all([
				t.page.waitForRequest((request) => isView(request.url()), { timeout: 30000 }),
				t.goto('/app/analytics?e2e', { settleMs: 0 }),
			]);
			await t.noFailedRequests('no requests failed before sign-out');
			const [canceled] = await recordRequestFailures(t, () => Promise.all([
				t.page.waitForEvent('requestfailed', { predicate: (request) => request === firstRead, timeout: 15000 }),
				t.page.evaluate(() => window.aacFrameSession.signOut()),
			]), (request, event) => request === firstRead && event.error === 'net::ERR_ABORTED');
			await t.equal('sign-out aborts the pending first-session view read', canceled.failure()?.errorText, 'net::ERR_ABORTED');
			await t.until('signed out', () => !!document.querySelector('.signin-page'), null, { timeout: 15000, hard: true });
			await checkRecordedRequestFailures(t, 'sign-out only canceled the first-session view read');
		} finally {
			release();
		}
		await t.app.signIn();
		await t.page.evaluate(() => window.aacFrameSession.recheck());
		await t.until('the next session draws Analytics', () => document.querySelectorAll('.ax-page .kpi').length === 5, null, { timeout: 30000, hard: true });
		const state = await t.page.evaluate(() => window.aacFrameAnalytics?.state?.() ?? null);
		await t.check('the next session\'s controller still runs, shown', !!state && state.stopped === false && state.shown === true, JSON.stringify(state));
		await t.page.click('.ax-tools-row .seg button:has-text("30D")');
		// B-10: the drawn control decides, not the controller's own snapshot: a page that stops
		// reflecting the range (or loses the 30D button) fails here.
		await t.until('the drawn range says 30D', () => {
			const on = document.querySelector('.ax-tools-row .seg button.on');
			return !!on && /30D/.test(on.textContent.trim()) && document.querySelectorAll('.ax-page .kpi').length === 5;
		}, null, { timeout: 10000, hard: true });
		await t.noFailedRequests('no requests failed in the next session');
		// The hints socket may fail one upgrade before its sign-out retry stops.
		await t.noConsoleErrors('console: only the hints socket retrying while signed out', { allow: [/WebSocket connection to 'ws:\/\/127\.0\.0\.1:\d+\/ws' failed: HTTP Authentication failed/] });
	},

	async 'analytics: every block is drawn from the view, and the controls come back drawn'(t) {
		await t.newContext({ viewport: { width: 1440, height: 900 }, serviceWorkers: 'block' });
		await t.app.signIn();
		await stubData(t);
		await openAnalytics(t);
		await t.check('no Slint dashboard is loaded for the tab', await t.page.evaluate(() => !document.querySelector('iframe.slint-frame')));
		const counts = await t.page.evaluate(() => ({
			cbm: document.querySelectorAll('.cbm-row').length,
			arcs: document.querySelectorAll('.donut-svg .arcs path').length,
			heat: document.querySelectorAll('.heat-grid .hc').length,
			bars: document.querySelectorAll('.daily-bars .db').length,
			stats: document.querySelectorAll('.stats3 .stat').length,
			agenda: document.querySelectorAll('.ag-line').length,
			quota: document.querySelectorAll('button.qh-row').length,
		}));
		await t.check(`cost by model lists the models (${counts.cbm})`, counts.cbm >= 8);
		await t.check(`the donut has its arcs (${counts.arcs})`, counts.arcs >= 4);
		await t.equal('the heatmap has 7 x 24 cells', counts.heat, 168);
		await t.check(`daily cost has its bars (${counts.bars})`, counts.bars >= 7);
		await t.equal('session stats has three numbers', counts.stats, 3);
		await t.check(`the agenda lists resets (${counts.agenda})`, counts.agenda >= 4);
		await t.check(`quota history lists the accounts (${counts.quota})`, counts.quota >= 4);
		await t.equal('no chart label overlaps another', await overlaps(t), []);
		await t.audit('analytics 1440');

		await t.step('range 30D: the page reads the range and the trend is laid out again', async () => {
			await t.page.click('.ax-tools-row .seg button:has-text("30D")');
			await t.until('30D drawn', () => document.querySelector('.ax-tools-row .seg button.on')?.textContent === '30D', null, { timeout: 15000 });
			await t.equal('the controller holds the range', (await viewState(t))?.range, '30d');
		});
		await t.step('token types: the trend stacks by type', async () => {
			await t.page.click('.trend-card .switch:has-text("Token types")');
			await t.until('stacked', () => document.querySelector('.trend-data')?.classList.contains('split'), null, { timeout: 10000 });
		});
		await t.step('model usage by cost and cost by model by tokens', async () => {
			await t.page.click('.donut-card .seg button:has-text("Cost")');
			await t.until('donut by cost', () => document.querySelector('.donut-card .seg button.on')?.textContent === 'Cost', null, { timeout: 10000 });
			await t.page.click('.cbm-card .seg button:has-text("Tokens")');
			await t.until('sorted by tokens', () => document.querySelector('.cbm-card .seg button.on')?.textContent === 'Tokens', null, { timeout: 10000 });
		});
		await t.step('a model row opens its detail; Escape closes it', async () => {
			await t.page.click('.cbm-row >> nth=0');
			await t.visible('.pop .mdetail', 'model detail open');
			await t.page.keyboard.press('Escape');
			await t.hidden('.pop .mdetail', 'model detail closed');
		});
		await t.step('the provider picker narrows every block to one provider', async () => {
			await t.page.click('.prov-btn');
			await t.visible('.pick-list', 'picker open');
			await t.page.click('.pick-row:has-text("Codex")');
			await t.until('Codex picked', () => document.querySelector('.prov-btn')?.textContent.includes('Codex'), null, { timeout: 15000 });
			await t.equal('the controller holds the provider', (await viewState(t))?.prov, 'codex');
			await t.page.click('.prov-btn');
			await t.page.click('.pick-row:has-text("All providers")');
			await t.until('all again', () => document.querySelector('.prov-btn')?.textContent.includes('All providers'), null, { timeout: 15000 });
		});
		await t.step('a custom range from the calendar', async () => {
			await t.page.click('.date-btn');
			await t.visible('.cal', 'calendar open');
			await painted(t, '.cal', 'calendar painted');
			await t.page.click('.cal-quick button:has-text("7 days")');
			await t.page.click('.cal-acts .btn.primary');
			await t.until('custom range drawn', () => document.querySelector('.date-btn .on') !== null, null, { timeout: 15000 });
			await t.equal('the controller holds a custom range', (await viewState(t))?.range, 'custom');
		});
		await t.step('90D reads its own answer and draws daily buckets', async () => {
			await t.page.locator('.ax-tools-row .seg button:has-text("90D")').click();
			await t.until('the controller holds 90D', () => window.__aacLastAnalytics?.state?.range === '90d', null, { timeout: 10000 });
			await t.until('the 90-day answer is drawn', () => /Daily buckets/.test(document.querySelector('.trend-card')?.textContent || ''), null, { timeout: 15000 });
		});
		await t.step('a custom range across months, from the month grid', async () => {
			await t.page.click('.date-btn');
			await t.visible('.cal', 'calendar open');
			await painted(t, '.cal', 'calendar painted');
			const thisMonth = await t.page.textContent('.cal-month');
			await t.page.click('.cal-nav button[aria-label="Previous month"]');
			await t.until('the previous month is shown', (m) => document.querySelector('.cal-month')?.textContent !== m, thisMonth, { timeout: 5000 });
			// the 10th of last month, then the 1st of this month
			await t.page.click('.cal-day:not([disabled]) >> text="10"');
			await t.page.click('.cal-nav button[aria-label="Next month"]');
			await t.page.click('.cal-day:not([disabled]) >> text="1"');
			await t.page.click('.cal-acts .btn.primary');
			await t.until('custom range drawn', () => document.querySelector('.date-btn .on') !== null, null, { timeout: 15000 });
			await t.until('the controller holds a custom range', () => window.__aacLastAnalytics?.state?.range === 'custom', null, { timeout: 10000 });
			// the range runs from the 10th of last month to the 1st of this one
			const date = await t.page.evaluate(() => window.__aacLastAnalytics?.usage?.head?.date ?? document.querySelector('.date-btn .tnum')?.textContent ?? '');
			await t.check('the range spans two months', /^\w{3} 10 to \w{3} 1$/.test(date.trim()), date);
		});
		await t.step('a quota row opens its focus chart, laid out in its own box', async () => {
			await t.page.click('button.qh-row >> nth=0');
			await t.until('focus chart drawn', () => !!document.querySelector('.focus-box svg path'), null, { timeout: 15000 });
			await t.equal('no focus label overlaps another', await overlaps(t), []);
		});
		await t.step('hovering the trend shows a reading', async () => {
			await t.page.locator('.ax-tools-row .seg button:has-text("7D")').click();
			const box = await t.page.locator('.trend-hit').boundingBox();
			await t.page.mouse.move(box.x + box.width * 0.6, box.y + box.height / 2);
			// a fine pointer reads it in the floating card; a touch screen in the readout row
			await t.until('a reading is shown', () => {
				const card = document.querySelector('.trend-hit .ro-card');
				const bar = document.querySelector('.trend-card .ro-bar .ro-time');
				return (card && card.getBoundingClientRect().width > 0 && /\d/.test(card.textContent)) || (bar && /\d/.test(bar.textContent));
			}, null, { timeout: 5000 });
			await t.page.mouse.move(box.x + box.width * 0.6, box.y - 40);
		});
	},

	async 'analytics: a time no computer was read reads "Not read" in every series on the folded Duo'(t) {
		const f = FORMATS.find((x) => x.name === 'duo-folded');
		await t.newContext({ viewport: { width: f.width, height: f.height }, isMobile: true, hasTouch: true, serviceWorkers: 'block' });
		await t.app.signIn();
		await stubData(t, { gapAll: true });
		await openAnalytics(t, f.safe);
		await t.until('the gap is marked', () => !!document.querySelector('.trend-card rect.ax-gap'), null, { timeout: 15000 });
		// the trend sits below the fold on the folded Duo
		await t.page.locator('.trend-hit').scrollIntoViewIfNeeded();
		const band = await t.page.locator('.trend-card rect.ax-gap').first().boundingBox();
		const hit = await t.page.locator('.trend-hit').boundingBox();
		await t.page.touchscreen.tap(band.x + band.width / 2, hit.y + hit.height / 2);
		await t.until('a reading is shown', () => /\d/.test(document.querySelector('.trend-card .ro-bar .ro-time')?.textContent || ''), null, { timeout: 5000 });
		const bar = (await t.page.textContent('.trend-card .ro-bar')).replace(/\s+/g, ' ');
		await t.check('every series reads "Not read"', (bar.match(/Not read/g) || []).length === 6, bar);
		await t.check('no stray "All" before it', !/All Not read/.test(bar), bar);
		await t.check('no made-up $0.00', !/\$0\.00/.test(bar), bar);
	},

	// D4 / analytics-gap-line: the usage line never runs through an unread stretch. On a 402 px phone and at
	// 1920x1080 the drawn Tokens and Cost paths are the view's own, they break at the band, and no subpath is
	// drawn inside it. The readout next to the gap still says "Not read" (the check above, at the folded Duo).
	async 'analytics: the trend line breaks at a gap on a phone and at 1920x1080'(t) {
		for (const f of [
			{ name: 'iphone-874', width: 402, height: 874, safe: '0,0,34,0' },
			{ name: 'desktop-1920', width: 1920, height: 1080, safe: '' },
		]) {
			await t.step(f.name, async () => {
				await t.newContext({ viewport: { width: f.width, height: f.height }, isMobile: f.width < 500, hasTouch: f.width < 500, serviceWorkers: 'block' });
				await t.app.signIn();
				await stubData(t, { gapAll: true });
				await openAnalytics(t, f.safe);
				await t.until('the gap is marked', () => !!document.querySelector('.trend-card rect.ax-gap'), null, { timeout: 15000 });
				// the paths are laid out for the box: the first view is built at the 1320 default until it reports
				await t.until('the trend is laid out for its box', () => {
					const svg = document.querySelector('.trend-card svg.axes');
					const box = document.querySelector('.trend-box');
					const plot = document.querySelector('.trend-data > svg > g');
					return (
						!!svg && !!box && !!plot &&
						Math.abs(svg.getBoundingClientRect().width - box.getBoundingClientRect().width) < 2 &&
						/scale\(1\.0000 1\.0000\)/.test(plot.getAttribute('transform') || '')
					);
				}, null, { timeout: 15000 });
				const m = await t.page.evaluate(() => {
					const v = window.__aacLastAnalytics?.usage?.trend;
					const data = document.querySelector('.trend-data');
					if (!v?.paths || !data) return null;
					const token = data.querySelector('.tr-total path:nth-child(2)')?.getAttribute('d') || '';
					const cost = [...data.querySelectorAll('svg > g > path')].at(-1)?.getAttribute('d') || '';
					const subs = (d) => {
						const out = [];
						for (const [, cmd, x, y] of d.matchAll(/([ML])(-?[\d.]+) (-?[\d.]+)/g)) {
							if (cmd === 'M') out.push([]);
							out.at(-1)?.push([Number(x), Number(y)]);
						}
						return out;
					};
					return { token, cost, wire: v.paths, gaps: v.gaps, ph: v.ph, subs: { token: subs(token), cost: subs(cost) } };
				});
				await t.check(`${f.name}: the Tokens line is the view's own`, m?.token === m?.wire?.totalLine, (m?.token || '(none)').slice(0, 90));
				await t.check(`${f.name}: the Cost line is the view's own`, m?.cost === m?.wire?.cost, (m?.cost || '(none)').slice(0, 90));
				const band = m?.gaps?.[0];
				await t.check(`${f.name}: the gap band is drawn`, !!band && band.x1 > band.x0, JSON.stringify(m?.gaps ?? null));
				for (const key of ['token', 'cost']) {
					const subs = m?.subs?.[key] || [];
					await t.check(`${f.name} ${key}: the line breaks at the gap`, subs.length >= 2, `${subs.length} subpaths`);
					const crossing = band ? subs.filter((s) => s.some(([x]) => x > band.x0 + 0.5 && x < band.x1 - 0.5)).length : -1;
					await t.check(`${f.name} ${key}: no subpath is drawn through the band`, crossing === 0, `${crossing} crossing`);
					// nothing flat at zero in the band's place: a gap is not a $0 reading
					const inside = band ? subs.filter((s) => s.every(([x]) => x >= band.x0 + 0.5 && x <= band.x1 - 0.5)) : [];
					await t.check(`${f.name} ${key}: no series drawn inside the band`, inside.length === 0, `${inside.length} inside`);
				}
				await t.audit(`analytics gap ${f.name}`);
			});
		}
	},

	// AAC-FOLLOWUPS compare-chart-label-overlap (hotfix 28 device check): Compare weekly across four Claude accounts,
	// three at the same 20% and one long address at 93%. On the iPhone the stacked end labels sat under 1 px apart and
	// the long address's label was dropped. Every line is named at its end, clear of every other chart label.
	async 'analytics compare: every line is named at its end, clear of the other labels, on phones and desktop'(t) {
		const cmpAccounts = [
			account('claude-one', 'claude', 'one.claude@example.invalid', 'max', [quota('seven_day', 'Weekly usage', 20, 10080, 3000)]),
			account('claude-alpha', 'claude', 'sam@alpha.example', 'max', [quota('seven_day', 'Weekly usage', 20, 10080, 3000)]),
			account('claude-beta', 'claude', 'sam@beta.example', 'max', [quota('seven_day', 'Weekly usage', 20, 10080, 3000)]),
			account('claude-long', 'claude', 'a.very.long.example.name@example.invalid', 'pro', [quota('seven_day', 'Weekly usage', 93, 10080, 3500)]),
		];
		const compareFormats = FORMATS.filter((x) => ['iphone', 'duo-folded', 'desktop-1440'].includes(x.name));
		const iphone = compareFormats.find((x) => x.name === 'iphone');
		compareFormats.splice(compareFormats.indexOf(iphone) + 1, 0, { ...iphone, name: 'iphone-874', height: 874 });
		for (const f of compareFormats) {
			await t.step(f.name, async () => {
				await t.newContext({ viewport: { width: f.width, height: f.height }, isMobile: f.mobile, hasTouch: f.mobile, serviceWorkers: 'block' });
				await t.app.signIn();
				await t.app.stub('/api/accounts/dashboard', { ...DASHBOARD, accounts: cmpAccounts });
				await serveView(t, (url) => analyticsFixture({ range: url.searchParams.get('range') || '7d', accounts: cmpAccounts }));
				await openAnalytics(t, f.safe);
				await t.page.locator('button.qh-row[data-probe="qrow:claude-one"]').click();
				await t.until('focus chart drawn', () => !!document.querySelector('.focus-box svg path'), null, { timeout: 15000 });
				await t.page.locator('.focus .switch').click();
				await t.until('compare is on', () => document.querySelector('.focus .switch')?.getAttribute('aria-checked') === 'true', null, { timeout: 10000 });
				// laid out for its box: the labels stop moving (TOOL-ISSUES 39), checked over three polls in a row
				await t.until('compare labels settled', () => {
					const now = JSON.stringify([...document.querySelectorAll('.focus-box svg text')].map((el) => [el.textContent, el.getAttribute('x'), el.getAttribute('y')]));
					const s = (window.__cmpSettle ||= { last: '', same: 0 });
					s.same = now === s.last && now.length > 2 ? s.same + 1 : 0;
					s.last = now;
					return s.same >= 3;
				}, null, { timeout: 15000 });
				const got = await t.page.evaluate(() => {
					const boxes = [...document.querySelectorAll('.focus-box svg text')].map((el) => {
						const range = document.createRange();
						range.selectNodeContents(el);
						return { text: el.textContent.trim(), r: range.getBoundingClientRect() };
					}).filter((b) => b.text && b.r.width > 0);
					const ends = boxes.filter((b) => /^\S.* \d+%$/.test(b.text));
					const near = [];
					for (const e of ends) for (const o of boxes) {
						if (o === e) continue;
						const gx = Math.max(o.r.left - e.r.right, e.r.left - o.r.right), gy = Math.max(o.r.top - e.r.bottom, e.r.top - o.r.bottom);
						if (gx < 1.5 && gy < 1.5) near.push(`"${e.text}" / "${o.text}" (gap ${Math.max(gx, gy).toFixed(1)} px)`);
					}
					return { ends: ends.map((b) => b.text), near };
				});
				await t.equal(`${f.name}: one end label per compared account`, got.ends.length, 4);
				await t.check(`${f.name}: the 93% line is named`, got.ends.some((x) => /^a\.very\.long\S* 93%$/.test(x)), got.ends.join(' | '));
				await t.equal(`${f.name}: every end label is clear of the other chart labels`, got.near, []);
				await t.page.locator('.focus-box').scrollIntoViewIfNeeded();
				await t.crop(`analytics-compare-${f.name}`, await t.page.evaluate(() => { const r = document.querySelector('.focus').getBoundingClientRect(); return { x: 0, y: Math.max(0, r.y - 10), width: innerWidth, height: Math.min(innerHeight - Math.max(0, r.y - 10), r.height + 20) }; }), `${f.name}: Compare weekly across four Claude accounts, end labels`);
				if (f.name === 'iphone-874') await t.shot('analytics-compare-iphone-874-full', 'Compare weekly across four Claude accounts in a 402x874 iPhone viewport, end labels clear');
			});
		}
	},

	async 'analytics: each format lays the page out with nothing sideways and no overlapping labels'(t) {
		for (const f of FORMATS) {
			await t.step(f.name, async () => {
				await t.newContext({ viewport: { width: f.width, height: f.height }, isMobile: f.mobile, hasTouch: f.mobile, serviceWorkers: 'block' });
				await t.app.signIn();
				// two years kept, so "All" has weekly buckets over two years; and no computer read from five to three
				// days ago, so the 7D trend carries a gap band whose caption shares a line with "Logs read"
				await stubData(t, { keptDays: 730, gapAll: true });
				await openAnalytics(t, f.safe);
				// The trend is drawn for its box only after the controller has rebuilt the view for the reported
				// size (the first view is laid out at the 1320x380 default until then, so the SVG's width already
				// matches the box while its labels are still the default-width ones: TOOL-ISSUES 40). Wait for the
				// view's own laid-out width and height to be the box's, and for the chart's plot scale to be 1:1
				// (the paths are scaled, not relaid out, until the reported size's view arrives).
				await t.until('the trend is laid out for its box', () => {
					const svg = document.querySelector('.trend-card svg.axes');
					const box = document.querySelector('.trend-box');
					const view = window.__aacLastAnalytics?.usage?.trend;
					const plot = document.querySelector('.trend-data > svg > g');
					if (!svg || !box || !view || !plot) return false;
					const b = box.getBoundingClientRect();
					return (
						Math.abs(svg.getBoundingClientRect().width - b.width) < 2 &&
						Math.abs(view.w - b.width) < 2 && Math.abs(view.h - b.height) < 2 &&
						/scale\(1\.0000 1\.0000\)/.test(plot.getAttribute('transform') || '')
					);
				}, null, { timeout: 15000 });
				await t.until('the gap is marked', () => !!document.querySelector('.trend-card rect.ax-gap'), null, { timeout: 15000 });
				const wide = await t.page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
				await t.equal(`${f.name}: no sideways scroll`, wide, 0);
				await t.equal(`${f.name}: no chart label overlaps another`, await overlaps(t), []);
				await t.audit(`analytics ${f.name}`);
				// The standard audit caps its walk at 12 intermediate stops. Size
				// the overflow walk from the document so tall layouts get every
				// overlapping viewport between the first and last.
				const maxStops = await t.page.evaluate(() => {
					const page = document.scrollingElement;
					return Math.ceil((page.scrollHeight - page.clientHeight) / (innerHeight * 0.8));
				});
				if (maxStops > 12) {
					await t.noOverflow(`${f.name}: no overflow or clipped text along the entire page`, { maxStops });
				}
				// the long ranges: 90 days (month starts on a phone) and All over two years (weekly buckets)
				for (const [button, sub] of [['90D', /Daily buckets/], ['All', /Weekly buckets/]]) {
					await t.page.locator(`.ax-tools-row .seg button:has-text("${button}")`).click();
					await t.until(`${button} drawn`, (re) => new RegExp(re).test(document.querySelector('.trend-card')?.textContent || ''), sub.source, { timeout: 20000 });
					await t.until(`${button} axis laid out`, () => document.querySelectorAll('.trend-card svg.axes text').length > 3, null, { timeout: 10000 });
					await t.equal(`${f.name} ${button}: no chart label overlaps another`, await overlaps(t), []);
					if (button === 'All') {
						// two years kept: the range label names both years, whole, inside the window
						const d = await t.page.evaluate(() => {
							const b = document.querySelector('.date-btn');
							return { text: b?.querySelector('.tnum')?.textContent.trim() ?? '', cut: !b || b.scrollWidth > b.clientWidth + 1 || b.getBoundingClientRect().right > innerWidth };
						});
						await t.check(`${f.name} All: the range label names both years`, /^\w{3} \d{1,2}, \d{4} to \w{3} \d{1,2}, \d{4}$/.test(d.text), d.text);
						await t.check(`${f.name} All: the range label is not cut`, !d.cut, JSON.stringify(d));
						if (f.mobile && ['iphone', 'duo-folded'].includes(f.name)) {
							await t.page.locator('.date-btn').scrollIntoViewIfNeeded();
							await t.crop(`analytics-all-years-${f.name}`, await t.page.evaluate(() => { const r = document.querySelector('.date-btn').getBoundingClientRect(); return { x: 0, y: Math.max(0, r.y - 50), width: innerWidth, height: r.height + 100 }; }), `${f.name}: All over two years, the range label with both years`);
						}
					}
					await t.equal(`${f.name} ${button}: no sideways scroll`, await t.page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth), 0);
				}
			});
		}
	},

	// analytics-loading-host-list: while the first read is under way the page shows its plain splash only —
	// no per-computer "queued" lines under the spinner.
	async 'analytics: the loading splash is plain, with no computer list'(t) {
		for (const f of [
			{ name: 'desktop', width: 1440, height: 900 },
			{ name: 'iphone', width: 402, height: 874, mobile: true, safe: '0,0,34,0' },
		]) {
			await t.step(f.name, async () => {
				await t.newContext({ viewport: { width: f.width, height: f.height }, isMobile: !!f.mobile, hasTouch: !!f.mobile, deviceScaleFactor: 1, serviceWorkers: 'block' });
				await t.app.signIn();
				// a first visit (nothing kept) whose data reads are all held: the page can only show its loading state
				const { release } = await holdData(t, scanningEverywhere);
				await t.goto(`/app/analytics?e2e${f.safe ? `&safe=${f.safe}` : ''}`, { settleMs: 300 });
				await t.until('the loading splash is on screen, the boot splash gone', () => !!document.querySelector('.route:not([hidden]) .ax-loading .page-splash') && !document.querySelector('.boot-splash') && !document.querySelector('.signin-page'), null, { timeout: 30000, hard: true });
				await t.page.waitForTimeout(400);
				if (t.args.shots) await t.shot(`analytics-loading-${f.name}`, `${f.name}: the Analytics loading state`);
				const loading = await t.page.evaluate(() => ({
					hostRows: document.querySelectorAll('.ax-loading .ld-host').length,
					text: document.querySelector('.ax-loading')?.textContent ?? '',
					bar: !!document.querySelector('.ax-loading .splash-bar'),
				}));
				await t.equal('no computer rows under the spinner', loading.hostRows, 0);
				await t.check('the splash names no computer', !/Ubuntu|Mac|Windows|Nas1|Alexis|Odroid|1070ti|queued/.test(loading.text), loading.text);
				await t.check('the plain splash keeps its bar', loading.bar);
				release();
				await t.until('the numbers land and the splash goes', () => document.querySelectorAll('.ax-page .kpi').length === 5 && !document.querySelector('.ax-loading'), null, { timeout: 30000, hard: true });
			});
		}
	},

	// cl-test-coverage-L2 / wave4-Astra-L4: TipLayer's Effect must measure the rendered `.tip-card`
	// width and clamp it inside the viewport and rail bounds on both left and right edges.
	async 'analytics: tip-card stays inside content and rail bounds at edges'(t) {
		for (const f of [
			{ name: 'duo-landscape', width: 951, height: 669, safe: '0,84,34,0', mobile: true },
			{ name: 'desktop-1024', width: 1024, height: 800, safe: '0,0,0,0', mobile: false },
		]) {
			await t.step(f.name, async () => {
				await t.newContext({
					viewport: { width: f.width, height: f.height },
					isMobile: f.mobile,
					hasTouch: f.mobile,
					deviceScaleFactor: 1,
					serviceWorkers: 'block',
				});
				await t.app.signIn();
				await stubData(t);
				await openAnalytics(t, f.safe);

				const targets = await t.page.evaluate(() => {
					const items = [...document.querySelectorAll('.ax-page [data-tip]')]
						.map((el, index) => {
							const r = el.getBoundingClientRect();
							const tip = el.getAttribute('data-tip') || '';
							return { index, tip, left: r.left, right: r.right, top: r.top, bottom: r.bottom, width: r.width, height: r.height };
						})
						.filter((x) => x.tip.length >= 20 && x.width > 0 && x.height > 0 && x.top >= 0 && x.bottom <= window.innerHeight);
					if (items.length === 0) return null;
					const leftmost = items.reduce((a, b) => (a.left < b.left ? a : b));
					const rightmost = items.reduce((a, b) => (a.right > b.right ? a : b));
					return { leftmost, rightmost };
				});
				await t.check(`${f.name}: found edge [data-tip] elements`, !!targets);

				for (const [edge, target] of [['left', targets.leftmost], ['right', targets.rightmost]]) {
					await t.page.mouse.move(0, 0);
					await t.page.mouse.move(target.left + target.width / 2, target.top + target.height / 2);
					await t.page.waitForSelector('.route:not([hidden]) .tip-card:not([hidden])', { timeout: 5000 });
					await t.page.waitForTimeout(100);
					const box = await t.page.evaluate(() => {
						const card = document.querySelector('.route:not([hidden]) .tip-card:not([hidden])');
						const r = card.getBoundingClientRect();
						const root = document.documentElement;
						const st = getComputedStyle(root);
						const px = (name) => parseFloat(st.getPropertyValue(name)) || 0;
						const chrome = root.getAttribute('data-chrome') || '';
						const side = root.getAttribute('data-rail-side') || '';
						const railW = px('--rail-w');
						const vw = window.innerWidth;
						let lo = 0;
						let hi = vw;
						if (chrome === 'rail') {
							if (side === 'left') lo = railW;
							else hi = vw - railW;
						}
						lo = Math.max(lo, px('--safe-left'));
						hi = Math.min(hi, vw - px('--safe-right'));
						return { left: r.left, right: r.right, width: r.width, lo, hi, vw, chrome };
					});
					if (f.name === 'duo-landscape') {
						await t.equal(`${f.name} ${edge}: rail chrome is active`, box.chrome, 'rail');
						await t.check(`${f.name} ${edge}: rail reduces content right bound`, box.hi < box.vw);
					}
					await t.check(
						`${f.name} ${edge} edge tip-card has positive width (${box.width.toFixed(1)}px)`,
						box.width > 40
					);
					await t.check(
						`${f.name} ${edge} edge tip-card [${box.left.toFixed(1)}, ${box.right.toFixed(1)}] stays inside content [${box.lo.toFixed(1)}, ${box.hi.toFixed(1)}]`,
						box.left >= box.lo - 0.5 && box.right <= box.hi + 0.5
					);
				}
			});
		}
	},
	// r50 device pass, shot 36: a tall tip on an element just under the phone's sticky top bar opened upward, under the
	// status bar and the clock. The card now picks above or below from its measured height, inside the band between the
	// header and the tab bar (or the insets), wherever the element sits.
	async 'analytics: a tall tip stays between the header and the tab bar'(t) {
		for (const f of [
			// the installed app under the status bar and clock (shot 36), and with no top inset
			{ name: 'iphone', width: 402, height: 874, safe: '62,0,34,0', mobile: true },
			{ name: 'iphone-no-inset', width: 402, height: 874, safe: '0,0,34,0', mobile: true },
			{ name: 'duo-folded', width: 466, height: 678, safe: '0,84,34,0', mobile: true },
			{ name: 'duo-landscape', width: 951, height: 669, safe: '0,84,34,0', mobile: true },
			{ name: 'desktop-1024', width: 1024, height: 800, safe: '0,0,0,0', mobile: false },
		]) {
			await t.step(f.name, async () => {
				await t.newContext({ viewport: { width: f.width, height: f.height }, isMobile: f.mobile, hasTouch: f.mobile, deviceScaleFactor: 1, serviceWorkers: 'block' });
				await t.app.signIn();
				await stubData(t);
				await openAnalytics(t, f.safe);
				const dots = await t.page.evaluate(() => document.querySelectorAll('.ax-page .info-dot[data-tip]').length);
				await t.check(`${f.name}: the KPI (i) tips are drawn`, dots > 0, `${dots}`);
				// each (i) dot, scrolled to just under the header (the shot: about 14 px below it), a little lower (where a
				// card that opened upward still reached the header), mid-page and near the tab bar
				for (let i = 0; i < dots; i++) {
					for (const spot of ['under-header', 'header+40', 'header+78', 'middle', 'bottom']) {
						const placed = await t.page.evaluate(([i, spot]) => {
							const dot = document.querySelectorAll('.ax-page .info-dot[data-tip]')[i];
							const head = [...document.querySelectorAll('.topbar, .band-head, .chrome')].map((e) => e.getBoundingClientRect()).filter((r) => r.height > 0 && r.top <= 1);
							const top = Math.max(0, ...head.map((r) => r.bottom));
							const tab = [...document.querySelectorAll('.tabbar')].map((e) => e.getBoundingClientRect()).filter((r) => r.height > 0);
							const bottom = Math.min(innerHeight, ...tab.map((r) => r.top));
							const want = spot === 'under-header' ? top + 14 : spot.startsWith('header+') ? top + Number(spot.slice(7)) : spot === 'middle' ? (top + bottom) / 2 : bottom - 40;
							window.scrollBy(0, dot.getBoundingClientRect().top - want);
							const r = dot.getBoundingClientRect();
							return { x: r.left + r.width / 2, y: r.top + r.height / 2, top: r.top, visible: r.top >= top && r.bottom <= bottom };
						}, [i, spot]);
						if (!placed.visible) continue;
						await t.page.waitForTimeout(150);
						await t.page.mouse.move(0, 0);
						await t.page.mouse.move(placed.x, placed.y);
						await t.page.waitForSelector('.route:not([hidden]) .tip-card:not([hidden])', { timeout: 5000 });
						await t.page.waitForTimeout(120);
						const box = await t.page.evaluate(() => {
							const card = document.querySelector('.route:not([hidden]) .tip-card:not([hidden])');
							const r = card.getBoundingClientRect();
							const st = getComputedStyle(document.documentElement);
							const px = (name) => parseFloat(st.getPropertyValue(name)) || 0;
							const head = [...document.querySelectorAll('.topbar, .band-head, .chrome')].map((e) => e.getBoundingClientRect()).filter((h) => h.height > 0 && h.top <= 1);
							const tab = [...document.querySelectorAll('.tabbar')].map((e) => e.getBoundingClientRect()).filter((h) => h.height > 0);
							return {
								top: r.top, bottom: r.bottom, height: r.height,
								bandTop: Math.max(px('--safe-top'), ...head.map((h) => h.bottom)),
								bandBottom: Math.min(innerHeight - px('--safe-bottom'), ...tab.map((h) => h.top)),
							};
						});
						await t.check(
							`${f.name} dot ${i} ${spot} (at y ${placed.top.toFixed(0)}): tip [${box.top.toFixed(1)}, ${box.bottom.toFixed(1)}] stays inside [${box.bandTop.toFixed(1)}, ${box.bandBottom.toFixed(1)}]`,
							box.height > 20 && box.top >= box.bandTop - 0.5 && box.bottom <= box.bandBottom + 0.5,
						);
						if (spot === 'under-header' && f.name === 'iphone' && i === dots - 1) await t.shot(`analytics-tip-under-header-${f.name}`, 'iPhone: the (i) tip on a KPI just under the top bar opens below it, clear of the clock');
					}
				}
			});
		}
	},

	// r50 device pass, shots 19, 63, 64, 66: phones keep the 340 px reading width; a wide window lets a long tip use
	// up to 560 px, so a one- or two-line explanation is not wrapped to three or four; no word sits alone on a last line.
	async 'analytics: tips are wider on wide windows and leave no orphaned word'(t) {
		for (const f of [
			{ name: 'iphone', width: 402, height: 874, safe: '0,0,34,0', mobile: true, cap: 340 },
			{ name: 'duo-folded', width: 466, height: 678, safe: '0,84,34,0', mobile: true, cap: 340 },
			{ name: 'duo-landscape', width: 951, height: 669, safe: '0,84,34,0', mobile: true, cap: 560 },
			{ name: 'desktop-1440', width: 1440, height: 900, safe: '0,0,0,0', mobile: false, cap: 560 },
		]) {
			await t.step(f.name, async () => {
				await t.newContext({ viewport: { width: f.width, height: f.height }, isMobile: f.mobile, hasTouch: f.mobile, deviceScaleFactor: 1, serviceWorkers: 'block' });
				await t.app.signIn();
				await stubData(t);
				await openAnalytics(t, f.safe);
				// the long tips on screen at the top of the page and in the provider row (Kimi Code, Qwen in shot 63)
				const count = await t.page.evaluate(() => [...document.querySelectorAll('.ax-page .prov-item[data-tip], .ax-page .info-dot[data-tip]')].length);
				await t.check(`${f.name}: long tips found`, count > 0, `${count}`);
				let wide = 0;
				for (let i = 0; i < count; i++) {
					const at = await t.page.evaluate((i) => {
						const el = [...document.querySelectorAll('.ax-page .prov-item[data-tip], .ax-page .info-dot[data-tip]')][i];
						el.scrollIntoView({ block: 'center' });
						const r = el.getBoundingClientRect();
						return { x: r.left + r.width / 2, y: r.top + r.height / 2, tip: el.getAttribute('data-tip') };
					}, i);
					await t.page.waitForTimeout(150);
					await t.page.mouse.move(0, 0);
					await t.page.mouse.move(at.x, at.y);
					await t.page.waitForSelector('.route:not([hidden]) .tip-card:not([hidden])', { timeout: 5000 });
					await t.page.waitForTimeout(120);
					const m = await t.page.evaluate(() => {
						const card = document.querySelector('.route:not([hidden]) .tip-card:not([hidden])');
						const st = getComputedStyle(card);
						const inner = card.clientWidth - parseFloat(st.paddingLeft) - parseFloat(st.paddingRight);
						// the words on one line, in the card's own font
						const probe = document.createElement('span');
						probe.style.cssText = `position:fixed;left:-9999px;top:0;white-space:nowrap;font:${st.font};letter-spacing:${st.letterSpacing}`;
						probe.textContent = card.textContent;
						document.body.append(probe);
						const natural = probe.getBoundingClientRect().width;
						probe.remove();
						const lineH = parseFloat(st.lineHeight);
						const lines = Math.round((card.clientHeight - parseFloat(st.paddingTop) - parseFloat(st.paddingBottom)) / lineH);
						// the last word's line against the word before it
						const node = card.firstChild;
						let orphan = false;
						if (node && node.nodeType === 3 && lines > 1) {
							const text = node.textContent.trimEnd();
							const last = text.lastIndexOf(' ');
							const prev = text.lastIndexOf(' ', last - 1);
							if (last > 0 && prev > 0) {
								const rect = (a, b) => { const range = document.createRange(); range.setStart(node, a); range.setEnd(node, b); return range.getClientRects()[0]; };
								const lastR = rect(last + 1, text.length);
								const prevR = rect(prev + 1, last);
								orphan = !!lastR && !!prevR && lastR.top > prevR.top + 2;
							}
						}
						return { width: card.getBoundingClientRect().width, inner, natural, lines, maxWidth: parseFloat(st.maxWidth), orphan, text: card.textContent };
					});
					await t.check(`${f.name} tip ${i}: max width ${m.maxWidth}px is ${f.cap}px or less`, m.maxWidth <= f.cap + 0.5);
					if (f.cap > 340) {
						await t.check(`${f.name} tip ${i}: a wide window allows ${f.cap}px (max width ${m.maxWidth}px)`, m.maxWidth >= f.cap - 0.5);
						// a tip with two lines' worth of words or less is never wrapped to three or four
						if (m.natural <= 2 * (f.cap - 18) - 24) await t.check(`${f.name} tip ${i}: ${m.lines} line(s) for ${m.natural.toFixed(0)} px of words ("${m.text.slice(0, 60)}...")`, m.lines <= 2);
						if (m.width > 340.5) wide++;
					}
					await t.check(`${f.name} tip ${i}: no word alone on the last line ("${m.text.slice(-40)}")`, !m.orphan);
				}
				if (f.cap > 340) await t.check(`${f.name}: at least one long tip uses more than 340 px`, wide > 0, `${wide}`);
			});
		}
	},

	// r50 device pass, shot 29: the Quota history row's no-history note ran into "Unavailable" and onto the next
	// provider's header, and the "Max 5-hour" chips broke as "5-/hour" on the long-named Claude row.
	async 'analytics: quota history rows keep their words inside the row'(t) {
		const rich = richDashboard({ rich: true });
		for (const f of [
			{ name: 'iphone', width: 402, height: 874, safe: '0,0,34,0', mobile: true },
			{ name: 'duo-folded', width: 466, height: 678, safe: '0,84,34,0', mobile: true },
			{ name: 'duo-landscape', width: 951, height: 669, safe: '0,84,34,0', mobile: true },
			{ name: 'desktop-1440', width: 1440, height: 900, safe: '0,0,0,0', mobile: false },
		]) {
			await t.step(f.name, async () => {
				await t.newContext({ viewport: { width: f.width, height: f.height }, isMobile: f.mobile, hasTouch: f.mobile, deviceScaleFactor: 1, serviceWorkers: 'block' });
				await t.app.signIn();
				await t.app.stub('/api/accounts/dashboard', rich);
				await serveView(t, (url) => analyticsFixture({ range: url.searchParams.get('range') || '7d', accounts: rich.accounts }));
				await openAnalytics(t, f.safe);
				const rows = await t.page.evaluate(() => [...document.querySelectorAll('.ax-page button.qh-row')].map((row) => {
					const box = row.getBoundingClientRect();
					const textRects = (el) => {
						if (!el) return [];
						const range = document.createRange();
						range.selectNodeContents(el);
						return [...range.getClientRects()].filter((r) => r.width > 0 && r.height > 0).map((r) => ({ left: r.left, right: r.right, top: r.top, bottom: r.bottom }));
					};
					const parts = {
						acct: textRects(row.querySelector('.qh-acct')),
						na: textRects(row.querySelector('.qh-na')),
						used: textRects(row.querySelector('.qh-used')),
						next: textRects(row.querySelector('.qh-next')),
					};
					const chips = [...row.querySelectorAll('.qh-acct > .q3')].map((c) => ({ text: c.textContent, lines: textRects(c).length }));
					return { label: row.querySelector('.qh-label')?.textContent ?? '', na: row.querySelector('.qh-na')?.textContent ?? '', box: { top: box.top, bottom: box.bottom, left: box.left, right: box.right }, parts, chips };
				}));
				await t.check(`${f.name}: quota rows drawn`, rows.length > 3, `${rows.length}`);
				// r50 device recheck, shot 06: the "Google Antigravity CLI" group head wrapped to 2-3 lines at 402 px and on
				// the folded Duo. Every group head is one 40 px line now, and which head shows the counts is the stylesheet's
				// container query on the content box: under 600 px of content the counts leave whatever the window is. The
				// Duo on its side is 951 px wide but its 84 px rail leaves 867 px of content, so its heads keep the counts.
				const groups = await t.page.evaluate(() => {
					const content = document.querySelector('.content');
					const box = content?.getBoundingClientRect();
					const style = content && getComputedStyle(content);
					const contentWidth = box && style ? Math.round(box.width - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight)) : 0;
					const heads = [...document.querySelectorAll('.ax-page .qh-ghead')].map((head) => {
						const name = head.querySelector('b');
						const range = document.createRange();
						range.selectNodeContents(name);
						const rects = [...range.getClientRects()].filter((r) => r.width > 0 && r.height > 0);
						const counts = head.querySelector('.qh-meta');
						return { text: name.textContent.trim(), lines: rects.length, height: Math.round(head.getBoundingClientRect().height), hasCounts: !!counts, counts: !!counts?.getClientRects().length };
					});
					return { contentWidth, heads };
				});
				const { contentWidth, heads } = groups;
				const narrow = contentWidth < 600;
				await t.check(`${f.name}: ${contentWidth} px of content drawn`, contentWidth > 0);
				await t.check(`${f.name}: quota groups drawn`, heads.length > 1, heads.map((h) => h.text).join(' | '));
				for (const h of heads) await t.check(`${f.name} group "${h.text}": one 40 px line`, h.lines === 1 && h.height === 40, JSON.stringify(h));
				await t.check(`${f.name}: every head carries the counts`, heads.every((h) => h.hasCounts), JSON.stringify(heads.map((h) => h.hasCounts)));
				await t.check(`${f.name}: ${contentWidth} px of content ${narrow ? 'hides' : 'keeps'} the counts`, heads.every((h) => h.counts === !narrow), JSON.stringify(heads.map((h) => ({ text: h.text, counts: h.counts }))));
				await t.check(`${f.name}: a row with a long no-history note is drawn`, rows.some((r) => r.na.length > 30), rows.map((r) => r.na).join(' | '));
				const hit = (a, b) => a.left < b.right - 0.5 && b.left < a.right - 0.5 && a.top < b.bottom - 0.5 && b.top < a.bottom - 0.5;
				for (const r of rows) {
					const all = Object.entries(r.parts).flatMap(([k, rs]) => rs.map((x) => ({ k, ...x })));
					const out = all.filter((x) => x.top < r.box.top - 0.5 || x.bottom > r.box.bottom + 0.5);
					await t.check(`${f.name} ${r.label}: every word stays inside its row`, out.length === 0, JSON.stringify(out));
					const clashes = [];
					const keys = Object.keys(r.parts);
					for (let i = 0; i < keys.length; i++) for (let j = i + 1; j < keys.length; j++)
						for (const a of r.parts[keys[i]]) for (const b of r.parts[keys[j]]) if (hit(a, b)) clashes.push(`${keys[i]}/${keys[j]}`);
					await t.check(`${f.name} ${r.label}: no words overlap (note, use, next reset, account)`, clashes.length === 0, clashes.join(', '));
					for (const c of r.chips) await t.check(`${f.name} ${r.label}: chip "${c.text}" on one line`, c.lines <= 1, `${c.lines} lines`);
				}
				if (f.name === 'iphone') {
					await t.page.evaluate(() => [...document.querySelectorAll('.ax-page button.qh-row')].find((r) => (r.querySelector('.qh-na')?.textContent ?? '').length > 30)?.scrollIntoView({ block: 'center' }));
					await t.crop('analytics-quota-rows-iphone', '.ax-page .quota-card', 'iPhone: Quota history rows, the long no-history note and the Max 5-hour chips inside their rows');
				}
			});
		}
	},
};
