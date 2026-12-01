// The Analytics page's provider marks (MASTER row 39; AF analytics-icons-dup): in Duo open landscape the Z.ai and
// Qwen marks drew a second copy below the row, which is the dark-theme layer of a two-layer mark landing in a second
// grid row of its 16 px box (the 2026-11-28 `.pmark .mk.dk` fix). ui/icons.rs ProviderMark + Mark, and app.css's
// `.pmark` rules. Both poses from the report: the Duo open on its side (951x669) and the phone turned (874x402).
//
// The check measures the DOM: every branded `.pmark` holds exactly one visible image inside its one-mark box.
// The fixture's unbranded local model reserves an empty box.
import { analyticsFixture } from '../device/analytics-fixture.mjs';
import { serveView } from './analytics-page.check.mjs';


const at = (minutes) => new Date(Date.now() + minutes * 60_000).toISOString();
const quota = (key, label, used, minutes, reset) => ({ key, label, usedPercent: used, remainingPercent: 100 - used, resetAt: at(reset), windowMinutes: minutes });
const account = (id, provider, email, plan, windows, extra = {}) => ({
	id, provider, providerLabel: provider, label: email, email, plan, platform: 'ubuntu', host: 'ubuntu', source: 'fixture', status: 'ok', message: null,
	fetchedAt: at(-2), sampledAt: at(-2), isActive: false, hidden: false, trayHidden: false, windows, capabilities: {}, signInNeeded: [], ...extra,
});
const ACCOUNTS = [
	account('claude-1', 'claude', 'a.very.long.example.name@example.invalid', 'pro', [quota('five_hour', 'Five-hour usage', 9, 300, 160), quota('seven_day', 'Weekly usage', 93, 10080, 3500)]),
	account('codex-1', 'codex', 'codex.primary.workspace@example.invalid', 'pro', [quota('five_hour', '5h', 55, 300, 130), quota('seven_day', 'week', 44, 10080, 2300)], { isActive: true }),
	account('zai-1', 'zai', 'zai.coding.plan.example@example.invalid', 'pro', [quota('five_hour', 'Five-hour usage', 27, 300, 120)]),
];
const DASHBOARD = { schemaVersion: 1, updatedAt: at(-1), accounts: ACCOUNTS, providers: [], settings: { refreshIntervalSeconds: 60, hiddenProviders: [], hiddenAccountIds: [], trayHiddenProviders: [] } };

async function stubData(t) {
	await t.app.stub('/api/accounts/dashboard', DASHBOARD);
	await serveView(t, (url) => {
		const range = url.searchParams.get('range') || '7d';
		return analyticsFixture({ range, accounts: ACCOUNTS });
	});
}

async function openAnalytics(t, safe = '') {
	await t.goto(`/app/analytics?e2e${safe ? `&safe=${safe}` : ''}`, { settleMs: 300 });
	await t.until('Analytics drawn from its view', () => {
		const page = document.querySelector('.ax-page');
		return !!page && page.querySelectorAll('.kpi').length === 5 && page.querySelectorAll('.qh-group').length > 0;
	}, null, { timeout: 60000, hard: true });
}

/** Every provider mark on the page, as the DOM has it: the box, and each image with whether it is painted and where. */
const marks = (t) => t.page.evaluate(() => [...document.querySelectorAll('.ax-page .pmark')].map((box) => {
	const b = box.getBoundingClientRect();
	return {
		provider: box.getAttribute('data-provider') || box.parentElement?.textContent?.trim().slice(0, 40) || '',
		box: { top: b.top, bottom: b.bottom, left: b.left, right: b.right, width: b.width, height: b.height },
		imgs: [...box.querySelectorAll('img')].map((img) => {
			const r = img.getBoundingClientRect();
			const style = getComputedStyle(img);
			return { painted: style.display !== 'none' && style.visibility !== 'hidden' && r.width > 0 && r.height > 0, top: r.top, bottom: r.bottom, left: r.left, right: r.right };
		}),
	};
}));

export const tests = {
	async 'analytics: every provider mark paints one layer inside its own box'(t) {
		for (const f of [
			{ name: 'duo-landscape', width: 951, height: 669, safe: '0,84,34,0' },
			{ name: 'phone-landscape', width: 874, height: 402, safe: '0,0,21,21' },
		]) {
			await t.step(f.name, async () => {
				await t.newContext({ viewport: { width: f.width, height: f.height }, isMobile: true, hasTouch: true, deviceScaleFactor: 1, serviceWorkers: 'block' });
				// the reported pose: the light artwork, whose second (dark) layer used to stack below it
				await t.page.addInitScript(() => { try { localStorage.setItem('aac-theme', 'light'); } catch {} });
				await t.app.signIn();
				await stubData(t);
				await openAnalytics(t, f.safe);

				await t.until('the provider row is drawn', () => document.querySelectorAll('.ax-page .prov-item .pmark').length >= 2, null, { timeout: 30000, hard: true });
				const row = await t.page.evaluate(() => [...document.querySelectorAll('.ax-page .prov-item')].map((el) => el.textContent.trim().slice(0, 40)));
				await t.check(`${f.name}: the Z.ai and Qwen rows are on screen`, row.some((x) => /Z\.ai/.test(x)) && row.some((x) => /Qwen/.test(x)), JSON.stringify(row));

				const list = await marks(t);
				await t.check(`${f.name}: the page draws provider marks`, list.length >= 2, `${list.length} marks`);
				const problems = [];
				for (const m of list) {
					const painted = m.imgs.filter((i) => i.painted);
					// The fixture's unbranded local model reserves an empty mark box.
					const expectedLayers = m.provider === 'local-vllm-qwen' ? 0 : 1;
					if (painted.length !== expectedLayers) problems.push(`${m.provider}: ${painted.length} painted image(s), expected ${expectedLayers}`);
					if (m.box.height > 18.5) problems.push(`${m.provider}: box is ${m.box.height.toFixed(1)}px tall (one mark is 16)`);
					for (const i of painted) {
						if (i.top < m.box.top - 1 || i.bottom > m.box.bottom + 1 || i.left < m.box.left - 1 || i.right > m.box.right + 1) {
							problems.push(`${m.provider}: painted image [${i.top.toFixed(1)}..${i.bottom.toFixed(1)}] leaves its box [${m.box.top.toFixed(1)}..${m.box.bottom.toFixed(1)}]`);
						}
					}
				}
				await t.equal(`${f.name}: no mark draws a second copy or leaves its box`, problems.join('; '), '');
				await t.check(`${f.name}: no sideways scroll`, await t.page.evaluate(() => document.scrollingElement.scrollWidth <= document.scrollingElement.clientWidth + 1));
			});
		}
	},
};
