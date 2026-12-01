// Records the Analytics view the page draws today, from the kit's own fixture and the JS composers, at a fixed
// instant and a fixed display zone: the golden the Rust composer (aac-views::analytics_model) is pinned to.
//
//   node tests/spec/views/analytics/record.mjs --write   # record cases.json (only where it differs)
//   node tests/spec/views/analytics/record.mjs           # verify: recompute and compare with cases.json
//
// Every expected word, number and pixel position is the JS composer's own answer; nothing here re-implements one.
import { readFileSync, writeFileSync } from 'node:fs';
import { installWasmSeam } from '../../../../web-dashboard/tests/wasm-seam-stub.mjs';
import { analyticsFixture } from '../../../../web-dashboard/tests/browser/device/analytics-fixture.mjs';

// The page tables (Antigravity columns, Cursor plans) come from the runtime, as on the page: the Node stub serves
// each canonical owner's own bytes.
installWasmSeam();
import {
	createAnalyticsPage,
} from '../../../../web-dashboard/public/analytics-page.mjs';
import { usageView, usageHead, trendPaths, activityData, pageRange, zoneName } from '../../../../web-dashboard/public/analytics-usage.mjs';
import { quotaView, agendaView } from '../../../../web-dashboard/public/analytics-quota.mjs';
import { analyticsSlintModel } from '../../../../web-dashboard/public/analytics-data.mjs';
import { homeFormatProbe } from '../../../../web-dashboard/public/view-model.mjs';

// A fixed instant, so every "read 2m ago", sample point and seeded fixture row is the same on every run.
// 2026-12-01T00:00:00Z is a Tuesday, 19:00 Monday evening in the default display zone (America/New_York).
const NOW = Date.UTC(2026, 11, 1, 0, 0, 0);
// Fix the display zone the record's words are written in (time-format.mjs defaults to the same zone).
const { setDisplayTimeZone } = await import('../../../../web-dashboard/public/time-format.mjs');
setDisplayTimeZone('America/New_York');

const at = (minutes) => new Date(NOW + minutes * 60_000).toISOString();
const quota = (key, label, used, minutes, reset) => ({
	key, label, usedPercent: used, remainingPercent: 100 - used, resetAt: at(reset), windowMinutes: minutes,
});
const account = (id, provider, email, plan, windows, extra = {}) => ({
	id, provider, providerLabel: provider, label: email, email, plan, platform: 'ubuntu', host: 'ubuntu',
	source: 'fixture', status: 'ok', message: null, fetchedAt: at(-2), sampledAt: at(-2), isActive: false,
	hidden: false, trayHidden: false, windows, capabilities: {}, signInNeeded: [], ...extra,
});

// The dashboard the kit's analytics-page check draws, with three more providers so every quota group's rules
// (the canonical weekly, a scoped weekly, an amount, an Antigravity CLI row with no T3 history) are in the record.
const ACCOUNTS = [
	account('claude-1', 'claude', 'a.very.long.example.name@example.invalid', 'pro', [quota('five_hour', 'Five-hour usage', 9, 300, 160), quota('seven_day', 'Weekly usage', 93, 10080, 3500)]),
	account('claude-2', 'claude', 'second.claude.account@example.invalid', 'max', [quota('five_hour', 'Five-hour usage', 100, 300, 210), quota('seven_day', 'Weekly usage', 7, 10080, 9000)]),
	account('codex-1', 'codex', 'codex.primary.workspace@example.invalid', 'pro', [quota('five_hour', '5h', 55, 300, 130), quota('seven_day', 'week', 44, 10080, 2300)], { isActive: true }),
	account('codex-2', 'codex', 'codex.second@example.invalid', 'plus', [quota('five_hour', '5h', 12, 300, 250), quota('seven_day', 'week', 31, 10080, 7000)]),
	account('zai-1', 'zai', 'zai.coding.plan.example@example.invalid', 'pro', [quota('usage-1', 'Five-hour usage', 27, 300, 120)]),
	account('muse-1', 'muse', 'muse.example@example.invalid', 'pro', [quota('seven_day', 'Weekly usage', 61, 10080, 5200)]),
	account('qwen-1', 'qwen', 'qwen.example@example.invalid', 'token plan', [quota('seven_day', 'Weekly usage', 81, 10080, 6100)]),
	account('kimi-1', 'kimi-code', 'kimi.example@example.invalid', 'pro', [quota('five_hour', 'Five-hour usage', 12, 300, 95)]),
	account('opencode-1', 'opencode-go', 'opencode.example@example.invalid', 'go', [quota('seven_day', 'Weekly usage', 3, 10080, 8300)]),
	account('mistral-1', 'mistral', 'mistral.example@example.invalid', 'vibe', [quota('seven_day', 'Weekly usage', 44, 10080, 4400)]),
	// The CLI weekly has no history in the analytics answer: its row says "No T3 Gemini weekly history in this range".
	account('antigravity-1', 'antigravity', 'antigravity.example@example.invalid', 'Google AI Pro', [
		quota('cli-gemini-weekly', 'T3 Gemini weekly', 37, 10080, 6100),
		quota('gemini-weekly', 'Gemini weekly', 52, 10080, 6100),
	]),
	// A scoped weekly limit beside the account weekly: the binding weekly is the scoped one, the row's main window the account's.
	account('claude-3', 'claude', 'scoped.limit.example@example.invalid', 'max', [
		quota('seven_day', 'Weekly usage', 21, 10080, 7200),
		quota('seven_day_fable', 'Fable', 96, 10080, 4100),
	]),
	// Cursor's monthly pools are amounts, never meters; the focus chart must not chart them.
	account('cursor-1', 'cursor', 'cursor.example@example.invalid', 'pro', [
		{ key: 'plan-reported', label: 'Included', kind: 'rate_limit', usedPercent: 64, remainingPercent: 36, windowMinutes: null, resetAt: at(2600) },
		{ key: 'credits', label: 'Credits', kind: 'balance', remaining: 1200, unit: 'credits' },
	]),
];
const DASHBOARD = {
	schemaVersion: 1, updatedAt: at(-1), accounts: ACCOUNTS, providers: [],
	settings: { refreshIntervalSeconds: 60, hiddenProviders: [], hiddenAccountIds: [], trayHiddenProviders: [] },
};

const sizes = { trend: { w: 700, h: 300 }, daily: { w: 700, h: 220 }, heat: { w: 700, cellW: 22 }, focus: { w: 900, h: 270 } };
const PAGE_STATES = [
	{ name: '7d-default', range: '7d', prov: 'all', open: [], compare: [], collapsed: [], donut: 'tokens', heat: 'cost', cbmSort: 'cost', sizes: {}, donutOpen: [] },
	{ name: '7d-open-compare', range: '7d', prov: 'all', open: ['claude-1', 'codex-1'], compare: ['codex-1'], collapsed: ['claude'], donut: 'cost', heat: 'tokens', cbmSort: 'tokens', sizes, donutOpen: ['_other'] },
	{ name: '24h-provider', range: '24h', prov: 'claude', open: ['claude-1'], compare: [], collapsed: [], donut: 'tokens', heat: 'cost', cbmSort: 'cost', sizes, donutOpen: [] },
];

/** One case's page object is the real `createAnalyticsPage()` state, set the way an action would set it. */
function pageFor(state) {
	const page = createAnalyticsPage();
	page.range = state.range;
	page.prov = state.prov;
	page.donut = state.donut;
	page.heat = state.heat;
	page.cbmSort = state.cbmSort;
	for (const id of state.open) page.open.add(id);
	for (const id of state.compare) page.compare.add(id);
	for (const provider of state.collapsed) page.collapsed.add(provider);
	for (const group of state.donutOpen) page.donutOpen.add(group);
	page.sizes = JSON.parse(JSON.stringify(state.sizes));
	page.sizes = { trend: null, daily: null, heat: null, focus: null, ...page.sizes };
	return page;
}

/** The validated rows and page range the usage blocks stand on, without the two function members. */
function dataRecord(A) {
	return {
		available: A.available, status: A.status, refreshing: A.refreshing, refreshingRemote: A.refreshingRemote,
		message: A.message, hours: A.hours, models: A.models, unreconciled: A.unreconciled, blend: A.blend,
		sessions: A.sessions, sessionTotal: A.sessionTotal, sessionSample: A.sessionSample,
		sessionsTruncated: A.sessionsTruncated, costMissing: A.costMissing, others: A.others,
		providers: A.providers, labels: A.providers.map((p) => [p, A.label(p)]),
		tools: A.providers.map((p) => [p, A.tools(p)]), apiPreset: A.apiPreset, apiKey: A.apiKey,
		apiFrom: A.apiFrom, fetched: A.fetched, resolution: A.resolution, history: A.history,
		availableFrom: A.availableFrom, win0: A.win0, win1: A.win1,
	};
}

/** The view frame-analytics.mjs sends for one answer and one page state, at NOW. */
function compose(payload, page, dashboard) {
	const usage = usageView(payload, page, { now: NOW, sizes: page.sizes });
	// quota and agenda run on the controller's minute clock (frame-analytics.mjs render()).
	const minute = Math.floor(NOW / 60_000) * 60_000;
	const quota = quotaView(payload, {
		now: minute, dashboard, open: page.open, compare: page.compare, collapsed: page.collapsed,
		focusWidth: page.sizes.focus?.w, focusHeight: page.sizes.focus?.h,
	});
	const agenda = agendaView(payload, { now: minute, dashboard });
	const view = analyticsSlintModel(null, { usage, quota, agenda, state: page, paths: trendPaths(usage.trend.geo) });
	const A = activityData(payload, NOW);
	return {
		head: usageHead(payload, page, { now: NOW }),
		usage,
		quota,
		agenda,
		view,
		data: dataRecord(A),
		range: pageRange(page, A, NOW),
	};
}

const cases = PAGE_STATES.map((state) => {
	const payload = analyticsFixture({ range: state.range, now: NOW, accounts: ACCOUNTS, keptDays: 120 });
	const page = pageFor(state);
	return {
		name: state.name,
		page: {
			range: page.range, prov: page.prov, split: page.split, cache: page.cache, donut: page.donut,
			heat: page.heat, cbmSort: page.cbmSort, open: state.open, compare: state.compare,
			collapsed: state.collapsed, donutOpen: state.donutOpen, sizes: page.sizes,
		},
		dashboard: DASHBOARD,
		payload,
		views: compose(payload, page, DASHBOARD),
	};
});

// The seam carries facts, not formatters (PORT-SEAM-DESIGN §2.1): the page's own format probe and its zone offsets
// over a window that covers every instant these cases write. A Rust composer proves both before it writes a word.
// The offsets are computed here (the calendar can reach the oldest stored day, ten years back), not by the page's
// homeZoneFacts, whose 120-day window is Home's: a published file is not widened for a test.
const DAY = 86_400_000;
const STEP = 6 * 3_600_000;
function wideZoneFacts(timeZone, now, pastDays, futureDays) {
	const day = Math.floor(now / DAY) * DAY;
	const parts = new Intl.DateTimeFormat('en-US', {
		timeZone, hourCycle: 'h23', year: 'numeric', month: 'numeric', day: 'numeric', hour: 'numeric', minute: 'numeric', second: 'numeric',
	});
	const offset = (ms) => {
		const p = Object.fromEntries(parts.formatToParts(ms).map(({ type, value }) => [type, value]));
		const local = Date.UTC(Number(p.year), Number(p.month) - 1, Number(p.day), Number(p.hour) % 24, Number(p.minute), Number(p.second));
		return Math.round((local - Math.floor(ms / 1000) * 1000) / 60_000);
	};
	const from = day - pastDays * DAY, to = day + futureDays * DAY;
	const offsets = [[from, offset(from)]];
	for (let t = from; t < to; ) {
		const current = offsets[offsets.length - 1][1];
		const next = Math.min(t + STEP, to);
		if (offset(next) === current) { t = next; continue; }
		let lo = t / 1000, hi = next / 1000;
		while (hi - lo > 1) {
			const mid = Math.floor((lo + hi) / 2);
			if (offset(mid * 1000) === current) lo = mid; else hi = mid;
		}
		offsets.push([hi * 1000, offset(hi * 1000)]);
		t = hi * 1000;
	}
	return { from, to, offsets };
}
const record = {
	version: 1, now: NOW, timeZone: 'America/New_York', zoneName: zoneName(NOW),
	probe: homeFormatProbe(),
	zone: wideZoneFacts('America/New_York', NOW, 3700, 400),
	cases,
};
const text = `${JSON.stringify(record)}\n`;
const here = new URL('./cases.json', import.meta.url);
if (process.argv.includes('--write')) {
	writeFileSync(here, text);
	console.log(`wrote cases.json: ${(text.length / 1e6).toFixed(2)} MB, ${cases.length} cases`);
} else {
	let current;
	try {
		current = readFileSync(here, 'utf8');
	} catch {
		console.error('cases.json is missing; run with --write');
		process.exit(2);
	}
	if (current !== text) {
		console.error(`cases.json differs from the JS composer's answer (${current.length} vs ${text.length} bytes)`);
		process.exit(1);
	}
	console.log(`cases.json is the JS composer's answer (${(text.length / 1e6).toFixed(2)} MB, ${cases.length} cases)`);
}
