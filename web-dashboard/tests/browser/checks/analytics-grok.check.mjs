import { analyticsFixture } from '../device/analytics-fixture.mjs';
import { serveView, ACCOUNTS, DASHBOARD } from './analytics-page.check.mjs';

const H = 3600_000;
const totalsOut = (t) => ({ ...t, costByType: null, costByTypeReconciled: false });
const zero = () => ({ inputTokens: 0, outputTokens: 0, cacheCreationTokens: 0, cacheReadTokens: 0, estimatedCostUsd: 0, fallbackCostUsd: 0 });
const add = (into, t) => {
	for (const k of Object.keys(zero())) into[k] += t[k] || 0;
	return into;
};

const TOOLS = [
	{ provider: 'cursor', label: 'Cursor', tool: 'cursor', model: 'composer-2', share: 0.3, usdPerMillion: 1.4 },
];

function withSwitchedComputer(view) {
	const activity = view.activity;
	const hours = [...new Set(activity.byHour.filter((row) => row.provider === 'codex').map((row) => row.hour))];
	for (const spec of TOOLS) {
		const total = zero();
		const days = new Map();
		const dayModels = new Map();
		hours.forEach((hour, i) => {
			const base = Math.round(800_000 * spec.share * (1 + (i % 5) / 4));
			const tok = { inputTokens: base, outputTokens: Math.round(base * 0.07), cacheCreationTokens: 0, cacheReadTokens: base * 3, estimatedCostUsd: (base * spec.usdPerMillion) / 1e6, fallbackCostUsd: 0 };
			add(total, tok);
			activity.byHour.push({ hour, provider: spec.provider, ...totalsOut(tok), requestCount: 3 });
			const date = hour.slice(0, 10);
			const day = days.get(date) || days.set(date, { date, provider: spec.provider, ...zero(), requestCount: 0 }).get(date);
			add(day, tok);
			day.requestCount += 3;
			const dm = dayModels.get(date) || dayModels.set(date, { date, provider: spec.provider, model: spec.model, ...zero() }).get(date);
			add(dm, tok);
		});
		activity.byDay.push(...[...days.values()].map(totalsOut));
		activity.byDayModel.push(...[...dayModels.values()].map(totalsOut));
		activity.providers.push({ provider: spec.provider, label: spec.label, totals: totalsOut(total), usageEvents: hours.length * 3, sessionCount: 4, tools: [spec.tool] });
		activity.models.push({ model: spec.model, provider: spec.provider, ...totalsOut(total), rates: null, tools: [spec.tool] });
		add(activity.totals, total);
		activity.sessions.sample.push({ key: `${spec.tool}-session-0001`.padEnd(16, '0').slice(0, 16), provider: spec.provider, lastActivity: hours.at(-1), models: [spec.model], target: null, ...totalsOut({ ...total }) });
		activity.sources = activity.sources.filter((row) => row.tool !== spec.tool);
		activity.sources.push({ tool: spec.tool, host: 'ubuntu', state: 'ok', lastScanAt: new Date(Date.now() - 4 * 60_000).toISOString(), rowCount: hours.length, detail: null });
		activity.sources.push({ tool: spec.tool, host: 'mac', state: 'not_installed', lastScanAt: null, rowCount: 0, detail: null });
		if (!view.providers.some((row) => row.provider === spec.provider)) {
			view.providers.push({ provider: spec.provider, label: spec.label, order: view.providers.length, visible: true, accountCount: 0, availableAccounts: 0, latestSampleAt: hours.at(-1), hasQuotaHistory: false, hasActivity: true });
		}
	}
	return view;
}

async function open(t, theme) {
	await t.newContext({ viewport: { width: 1440, height: 1000 }, serviceWorkers: 'block' });
	await t.page.addInitScript((value) => { try { localStorage.setItem('aac-theme', value); } catch {} }, theme);
	await t.app.signIn();
	await t.app.stub('/api/accounts/dashboard', DASHBOARD);
	await serveView(t, (url) => withSwitchedComputer(analyticsFixture({ range: url.searchParams.get('range') || '7d', accounts: ACCOUNTS })));
	await t.goto('/app/analytics?e2e', { settleMs: 300 });
	await t.until('Analytics drawn from its view', () => {
		const page = document.querySelector('.ax-page');
		return !!page && page.querySelectorAll('.kpi').length === 5 && page.querySelectorAll('.prov-item').length > 0;
	}, null, { timeout: 60000, hard: true });
}

const providerRow = (t) => t.page.evaluate(() => [...document.querySelectorAll('.ax-page .prov-item .q2')].map((el) => el.textContent.trim()));

const grokText = (t) => t.page.evaluate(() => {
	const page = document.querySelector('.ax-page');
	const words = (page?.innerText || '').split('\n').filter((line) => /grok/i.test(line));
	const marks = [...(page?.querySelectorAll('[data-model], [data-provider], [data-tool], [style]') || [])]
		.map((el) => [el.getAttribute('data-model'), el.getAttribute('data-provider'), el.getAttribute('data-tool'), el.getAttribute('style')].filter(Boolean).join(' '))
		.filter((text) => /grok/i.test(text));
	return [...words, ...marks];
});

export const tests = {
	async 'analytics: release 77 shows no Grok Build source anywhere, in light and dark'(t) {
		for (const theme of ['light', 'dark']) {
			await t.step(theme, async () => {
				await open(t, theme);
				const row = await providerRow(t);
				await t.check(`${theme}: the provider row names no Grok Build`, !row.some((x) => /grok/i.test(x)), JSON.stringify(row));
				await t.check(`${theme}: the provider row still names Cursor`, row.includes('Cursor'), JSON.stringify(row));

				await t.page.click('[data-probe="included-usage"]');
				await t.until('the Included usage grid is open', () => document.querySelectorAll('.inc-tool').length > 0, null, { timeout: 10000, hard: true });
				const tools = await t.page.evaluate(() => [...document.querySelectorAll('.inc-tool')].map((el) => el.textContent.trim()));
				await t.check(`${theme}: Included usage lists no Grok Build row`, !tools.some((x) => /grok/i.test(x)), JSON.stringify(tools));
				await t.check(`${theme}: Included usage still lists Cursor`, tools.includes('Cursor'), JSON.stringify(tools));

				await t.check(`${theme}: no Grok text or Grok-coloured mark on the page`, (await grokText(t)).length === 0, JSON.stringify(await grokText(t)));
				await t.check(`${theme}: no sideways scroll`, await t.page.evaluate(() => document.scrollingElement.scrollWidth <= document.scrollingElement.clientWidth + 1));
			});
		}
	},

	async 'analytics: the provider picker offers no Grok Build'(t) {
		await open(t, 'light');
		await t.page.click('.prov-btn');
		await t.until('the provider list is open', () => document.querySelectorAll('.pick-row').length > 0, null, { timeout: 10000, hard: true });
		const labels = await t.page.evaluate(() => [...document.querySelectorAll('.pick-row .pick-label')].map((el) => el.textContent.trim()));
		await t.check('the picker lists no Grok Build', !labels.some((x) => /grok/i.test(x)), JSON.stringify(labels));
		await t.check('the picker still lists Cursor', labels.includes('Cursor'), JSON.stringify(labels));
	},
};
