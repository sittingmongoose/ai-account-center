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
	{ provider: 'grok', label: 'Grok Build', tool: 'grok', model: 'grok-4.6', share: 0.6, usdPerMillion: 2.2 },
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

function withRefusedGrok(view) {
	const sources = view.activity.sources.filter((row) => row.tool !== 'grok');
	sources.push({ tool: 'grok', host: 'ubuntu', state: 'unreadable', cause: 'scanner_refused', detail: "this computer's usage scanner does not read this tool yet", lastScanAt: null, rowCount: 3 });
	const read = new Date(Date.now() - 40 * 60_000).toISOString();
	sources.push({ tool: 'grok', host: 'mac', state: 'cached', detail: null, lastScanAt: read, rowCount: 5 });
	sources.push({ tool: 'grok', host: 'windows', state: 'unreadable', cause: 'scanner_refused', detail: null, lastScanAt: read, rowCount: 2 });
	view.activity.sources = sources;
	return view;
}

function withGrokStates(view) {
	const sources = view.activity.sources.filter((row) => row.tool !== 'grok');
	const read = new Date(Date.now() - 40 * 60_000).toISOString();
	sources.push({ tool: 'grok', host: 'ubuntu', state: 'scanning', detail: 'reading 3 folders', lastScanAt: read, rowCount: 3 });
	sources.push({ tool: 'grok', host: 'mac', state: 'stale', detail: 'the last scan is old', lastScanAt: read, rowCount: 5 });
	sources.push({ tool: 'grok', host: 'windows', state: 'scan_failed', detail: 'the scanner stopped', lastScanAt: null, rowCount: 0 });
	sources.push({ tool: 'grok', host: 'nas1', state: 'not_installed', detail: null, lastScanAt: null, rowCount: 0 });
	sources.push({ tool: 'grok', host: 'alexis', state: 'unavailable', detail: 'the computer is offline', lastScanAt: read, rowCount: 2 });
	view.activity.sources = sources;
	return view;
}

function withGrokReadStates(view) {
	const sources = view.activity.sources.filter((row) => row.tool !== 'grok');
	const read = new Date(Date.now() - 40 * 60_000).toISOString();
	sources.push({ tool: 'grok', host: 'ubuntu', state: 'ok', detail: null, lastScanAt: read, rowCount: 3 });
	sources.push({ tool: 'grok', host: 'mac', state: 'no_usage', detail: null, lastScanAt: read, rowCount: 0 });
	sources.push({ tool: 'grok', host: 'windows', state: 'installed_no_logs', detail: null, lastScanAt: null, rowCount: 0 });
	sources.push({ tool: 'grok', host: 'nas1', state: 'no_reader', cause: 'no_local_usage_records', detail: null, lastScanAt: null, rowCount: 0 });
	view.activity.sources = sources;
	return view;
}

const grokCells = (t) => t.page.evaluate(() => {
	const tool = [...document.querySelectorAll('.inc-tool')].find((el) => el.textContent.trim() === 'Grok Build');
	const out = [];
	for (let el = tool?.nextElementSibling; el && el.classList.contains('inc-cell'); el = el.nextElementSibling) {
		out.push({ host: el.querySelector('.inc-host')?.textContent.trim() || '', text: el.textContent.trim(), tip: el.getAttribute('data-tip') || '' });
	}
	return out;
});

async function open(t, theme, shape = withSwitchedComputer) {
	await t.newContext({ viewport: { width: 1440, height: 1000 }, serviceWorkers: 'block' });
	await t.page.addInitScript((value) => { try { localStorage.setItem('aac-theme', value); } catch {} }, theme);
	await t.app.signIn();
	await t.app.stub('/api/accounts/dashboard', DASHBOARD);
	await t.app.stub('/api/accounts/registry', { providers: [], accounts: [], jobs: [], trash: [] });
	await serveView(t, (url) => shape(analyticsFixture({ range: url.searchParams.get('range') || '7d', accounts: ACCOUNTS })));
	await t.goto('/app/analytics?e2e', { settleMs: 300 });
	await t.until('Analytics drawn from its view', () => {
		const page = document.querySelector('.ax-page');
		return !!page && page.querySelectorAll('.kpi').length === 5 && page.querySelectorAll('.prov-item').length > 0;
	}, null, { timeout: 60000, hard: true });
}

const providerRow = (t) => t.page.evaluate(() => [...document.querySelectorAll('.ax-page .prov-item .q2')].map((el) => el.textContent.trim()));

const grokSwatch = (t) => t.page.evaluate(() => {
	const row = document.querySelector('.donut-legend .dl-row[data-model="grok-4.6"]');
	const sw = row?.querySelector('.sw');
	const probe = document.createElement('span');
	probe.style.background = 'var(--h-grok)';
	document.body.append(probe);
	const token = getComputedStyle(probe).backgroundColor;
	probe.remove();
	return { found: !!row, style: sw?.getAttribute('style') || '', painted: sw ? getComputedStyle(sw).backgroundColor : '', token, cursor: getComputedStyle(document.documentElement).getPropertyValue('--h-cursor').trim(), grok: getComputedStyle(document.documentElement).getPropertyValue('--h-grok').trim() };
});

export const tests = {
	async 'analytics: Grok Build is its own tool beside Cursor, with its own colour in light and dark'(t) {
		for (const [theme, hex, rgb] of [['light', '#B4234F', 'rgb(180, 35, 79)'], ['dark', '#FF7A9C', 'rgb(255, 122, 156)']]) {
			await t.step(theme, async () => {
				await open(t, theme);
				const row = await providerRow(t);
				await t.check(`${theme}: the provider row names Grok Build once`, row.filter((x) => x === 'Grok Build').length === 1, JSON.stringify(row));
				await t.check(`${theme}: the provider row still names Cursor`, row.includes('Cursor'), JSON.stringify(row));

				await t.page.click('[data-probe="included-usage"]');
				await t.until('the Included usage grid is open', () => document.querySelectorAll('.inc-tool').length > 0, null, { timeout: 10000, hard: true });
				const tools = await t.page.evaluate(() => [...document.querySelectorAll('.inc-tool')].map((el) => el.textContent.trim()));
				await t.check(`${theme}: Included usage lists Grok Build once`, tools.filter((x) => x === 'Grok Build').length === 1, JSON.stringify(tools));
				await t.check(`${theme}: Included usage still lists Cursor`, tools.includes('Cursor'), JSON.stringify(tools));
				await t.check(`${theme}: no Grok CLI no-reader entry is left`, !tools.some((x) => /Grok CLI/.test(x)), JSON.stringify(tools));

				const sw = await grokSwatch(t);
				await t.check(`${theme}: the grok-4.6 legend row is drawn`, sw.found, JSON.stringify(sw));
				await t.check(`${theme}: its swatch uses the Grok Build hue`, sw.style.includes('var(--h-grok)'), sw.style);
				await t.equal(`${theme}: the --h-grok token`, sw.grok.toUpperCase(), hex);
				await t.equal(`${theme}: the hue paints`, sw.token, rgb);
				await t.check(`${theme}: Grok Build and Cursor differ in colour`, sw.grok.toUpperCase() !== sw.cursor.toUpperCase(), `${sw.grok} vs ${sw.cursor}`);
				await t.check(`${theme}: no sideways scroll`, await t.page.evaluate(() => document.scrollingElement.scrollWidth <= document.scrollingElement.clientWidth + 1));
			});
		}
	},

	async 'analytics: a Grok Build cell an older scanner refused shows its state and no sentence on hover or press'(t) {
		await open(t, 'light', (view) => withRefusedGrok(withSwitchedComputer(view)));
		await t.page.click('[data-probe="included-usage"]');
		await t.until('the Included usage grid is open', () => document.querySelectorAll('.inc-tool').length > 0, null, { timeout: 10000, hard: true });
		const cells = await t.page.evaluate(() => {
			const tool = [...document.querySelectorAll('.inc-tool')].find((el) => el.textContent.trim() === 'Grok Build');
			const out = [];
			for (let el = tool?.nextElementSibling; el && el.classList.contains('inc-cell'); el = el.nextElementSibling) {
				out.push({ host: el.querySelector('.inc-host')?.textContent.trim() || '', text: el.textContent.trim(), tip: el.getAttribute('data-tip') || '' });
			}
			return out;
		});
		await t.check('the Grok Build row has its cells', cells.length >= 2, JSON.stringify(cells));
		const byHost = (host) => cells.find((cell) => cell.host.toLowerCase() === host);
		const refused = byHost('ubuntu');
		const timed = byHost('windows');
		const mac = byHost('mac');
		await t.check('the refused cell keeps its state', !!refused && /Read, partial/.test(refused.text), JSON.stringify(refused));
		await t.check('the refused cell with a full read keeps its state', !!timed && /Read, partial/.test(timed.text), JSON.stringify(timed));
		const lastRead = (mac?.tip.match(/^Last full read \S.*$/) || [''])[0];
		await t.check('the cached cell names only its last full read', lastRead.length > 'Last full read '.length, mac?.tip || '');
		const allowed = { ubuntu: '', windows: lastRead, mac: lastRead };
		const words = /scanner|does not read|not counted|could not be read/i;
		for (const [index, cell] of cells.entries()) {
			const host = cell.host.toLowerCase();
			if (host in allowed) await t.equal(`${cell.host}: the exact hover text`, cell.tip, allowed[host]);
			else await t.check(`${cell.host}: no sentence on hover`, !words.test(cell.tip), cell.tip);
			await t.page.evaluate((at) => {
				const tool = [...document.querySelectorAll('.inc-tool')].find((el) => el.textContent.trim() === 'Grok Build');
				let el = tool?.nextElementSibling;
				for (let i = 0; i < at && el; i++) el = el.nextElementSibling;
				el?.click();
			}, index);
			await t.until(`${cell.host}: the pressed cell's detail is shown`, (tip) => document.querySelector('.inc-detail')?.textContent.trim() === tip, cell.tip, { timeout: 5000 });
			const detail = await t.page.evaluate(() => document.querySelector('.inc-detail')?.textContent.trim() ?? null);
			if (host in allowed) await t.equal(`${cell.host}: the exact press text`, detail, allowed[host]);
			else await t.check(`${cell.host}: no sentence on press`, !words.test(detail), detail);
		}
	},

	async 'analytics: every Grok Build cell state shows its label and only its last full read'(t) {
		await open(t, 'light', (view) => withGrokStates(withSwitchedComputer(view)));
		await t.page.click('[data-probe="included-usage"]');
		await t.until('the Included usage grid is open', () => document.querySelectorAll('.inc-tool').length > 0, null, { timeout: 10000, hard: true });
		const cells = await grokCells(t);
		const byHost = (host) => cells.find((cell) => cell.host.toLowerCase() === host);
		const lastRead = (byHost('mac')?.tip.match(/^Last full read \S.*$/) || [''])[0];
		await t.check('the stale cell names its last full read', lastRead.length > 'Last full read '.length, byHost('mac')?.tip || '');
		const expected = {
			ubuntu: [/Scanning/, lastRead],
			mac: [/Stale/, lastRead],
			windows: [/Scan failed/, ''],
			nas1: [/Not installed/, ''],
			alexis: [/Unavailable/, lastRead],
		};
		for (const [host, [label, tip]] of Object.entries(expected)) {
			const cell = byHost(host);
			await t.check(`${host}: keeps its state label`, !!cell && label.test(cell.text), JSON.stringify(cell));
			await t.equal(`${host}: the exact hover text`, cell?.tip ?? null, tip);
			const index = cells.indexOf(cell);
			await t.page.evaluate((at) => {
				const tool = [...document.querySelectorAll('.inc-tool')].find((el) => el.textContent.trim() === 'Grok Build');
				let el = tool?.nextElementSibling;
				for (let i = 0; i < at && el; i++) el = el.nextElementSibling;
				el?.click();
			}, index);
			await t.until(`${host}: the pressed cell's detail is shown`, (want) => document.querySelector('.inc-detail')?.textContent.trim() === want, tip, { timeout: 5000 });
			const detail = await t.page.evaluate(() => document.querySelector('.inc-detail')?.textContent.trim() ?? null);
			await t.equal(`${host}: the exact press text`, detail, tip);
		}
	},

	async 'analytics: read, empty, reader-less and unread Grok Build cells show only a last full read'(t) {
		await open(t, 'light', (view) => withGrokReadStates(withSwitchedComputer(view)));
		await t.page.click('[data-probe="included-usage"]');
		await t.until('the Included usage grid is open', () => document.querySelectorAll('.inc-tool').length > 0, null, { timeout: 10000, hard: true });
		const cells = await grokCells(t);
		const byHost = (host) => cells.find((cell) => cell.host.toLowerCase() === host);
		const lastRead = (byHost('ubuntu')?.tip.match(/^Last full read \S.*$/) || [''])[0];
		await t.check('the read cell names its last full read', lastRead.length > 'Last full read '.length, byHost('ubuntu')?.tip || '');
		const expected = {
			ubuntu: [/Read/, lastRead],
			mac: [/No usage in range/, lastRead],
			windows: [/Installed, no logs yet/, ''],
			nas1: [/No local usage records/, ''],
			alexis: [/Not read/, ''],
		};
		for (const [host, [label, tip]] of Object.entries(expected)) {
			const cell = byHost(host);
			await t.check(`${host}: keeps its state label`, !!cell && label.test(cell.text), JSON.stringify(cell));
			await t.equal(`${host}: the exact hover text`, cell?.tip ?? null, tip);
			const index = cells.indexOf(cell);
			await t.page.evaluate((at) => {
				const tool = [...document.querySelectorAll('.inc-tool')].find((el) => el.textContent.trim() === 'Grok Build');
				let el = tool?.nextElementSibling;
				for (let i = 0; i < at && el; i++) el = el.nextElementSibling;
				el?.click();
			}, index);
			await t.until(`${host}: the pressed cell's detail is shown`, (want) => document.querySelector('.inc-detail')?.textContent.trim() === want, tip, { timeout: 5000 });
			const detail = await t.page.evaluate(() => document.querySelector('.inc-detail')?.textContent.trim() ?? null);
			await t.equal(`${host}: the exact press text`, detail, tip);
		}
	},

	async 'analytics: the provider picker offers Grok Build and narrows the page to it'(t) {
		await open(t, 'light');
		await t.page.click('.prov-btn');
		await t.until('the provider list is open', () => document.querySelectorAll('.pick-row').length > 0, null, { timeout: 10000, hard: true });
		const labels = await t.page.evaluate(() => [...document.querySelectorAll('.pick-row .pick-label')].map((el) => el.textContent.trim()));
		await t.check('the picker lists Grok Build once', labels.filter((x) => x === 'Grok Build').length === 1, JSON.stringify(labels));
		await t.check('the picker still lists Cursor', labels.includes('Cursor'), JSON.stringify(labels));
		await t.page.click('.pick-row:has-text("Grok Build")');
		await t.until('the picker shows Grok Build', () => document.querySelector('[data-probe="analytics-provider"]')?.textContent.trim() === 'Grok Build', null, { timeout: 15000, hard: true });
		await t.equal('the controller holds the grok provider', await t.page.evaluate(() => window.__aacLastAnalytics?.state?.prov ?? null), 'grok');
		await t.until('the model list narrows to Grok Build', () => [...document.querySelectorAll('.donut-legend .dl-row[data-model]')].every((el) => el.getAttribute('data-model') === 'grok-4.6'), null, { timeout: 15000 });
		const models = await t.page.evaluate(() => [...document.querySelectorAll('.donut-legend .dl-row[data-model]')].map((el) => el.getAttribute('data-model')));
		await t.check('the model list shows only Grok Build models', models.length > 0 && models.every((m) => m === 'grok-4.6'), JSON.stringify(models));
	},
};
