import { analyticsFixture } from '../device/analytics-fixture.mjs';
import { serveView, ACCOUNTS } from './analytics-page.check.mjs';

const TOK = { inputTokens: 1_000_000, outputTokens: 100_000, cacheCreationTokens: 0, cacheReadTokens: 10_000_000 };
const LISTED = { inputPerMillion: 4, outputPerMillion: 20, cacheCreationPerMillion: 0, cacheReadPerMillion: 0.2, source: 'builtin' };

const row = (provider, rates, cost) => ({
	model: 'gemini-4-argon', provider, tools: [provider], ...TOK,
	estimatedCostUsd: cost, fallbackCostUsd: null, costByType: null, costByTypeReconciled: false, rates,
});

const STATES = {
	'price-days-card-1-no-rate': [row('antigravity', null, 8)],
	'price-days-card-2-one-price': [row('antigravity', { ...LISTED, usedAt: 1796889600000 }, null)],
	'price-days-card-3-changed': [row('antigravity', { ...LISTED, usedAt: 1796889600000, changedAt: [1796112000000] }, 8)],
	'price-days-card-4-sentence-3': [row('antigravity', { ...LISTED, usedAt: 1796889600000, unlisted: true }, 8)],
	'price-days-card-5-not-logged': [
		row('antigravity', { ...LISTED, usedAt: 1796889600000 }, 8),
		row('omp', null, null),
	],
};

async function openAnalytics(t) {
	await t.goto('/app/analytics?e2e', { settleMs: 300 });
	await t.until('the frame is drawn, signed in', () => !!document.querySelector('.shell') && !document.querySelector('.signin-page') && !document.querySelector('.boot-splash'), null, { timeout: 30000, hard: true });
	await t.until('Analytics drawn from its view', () => !!document.querySelector('.ax-page') && document.querySelectorAll('.kpi').length === 5, null, { timeout: 60000, hard: true });
}

async function card(t, name, models) {
	await t.app.stub('/api/accounts/dashboard', { schemaVersion: 1, updatedAt: new Date().toISOString(), accounts: ACCOUNTS, providers: [], settings: { refreshIntervalSeconds: 60, hiddenProviders: [], hiddenAccountIds: [], trayHiddenProviders: [] } });
	await serveView(t, (url) => {
		const payload = analyticsFixture({ range: url.searchParams.get('range') || '30d', accounts: ACCOUNTS });
		payload.activity.models = models;
		return payload;
	});
	await openAnalytics(t);
	const found = await t.until('the model row is drawn', () => {
		const button = document.querySelector('.cbm-row[data-model="gemini-4-argon"]');
		if (!button) return false;
		button.click();
		return true;
	}, null, { timeout: 30000, hard: true }).catch(() => null);
	if (!found) throw new Error(`${name}: no model row`);
	await t.until('the card is open', () => {
		const rate = document.querySelector('.pop .md-rate');
		return !!rate && !!rate.textContent.trim();
	}, null, { timeout: 20000, hard: true });
	const said = await t.page.evaluate(() => document.querySelector('.pop .md-rate').textContent.trim());
	for (const [suffix, width, height] of [['1440', 1440, 1100], ['393', 393, 1000]]) {
		await t.viewport(width, height);
		await t.shot(`${name}-${suffix}`, `${name} at ${width}px: ${said.slice(0, 80)}`);
	}
	const closer = await t.page.$('.mdetail button[aria-label="Close"]');
	if (closer) await closer.click();
	return said;
}

export const tests = {
	async 'card pictures: the price sentences'(t) {
		for (const [name, models] of Object.entries(STATES)) {
			const said = await card(t, name, models);
			console.log(`${name}: ${said}`);
		}
	},
};
