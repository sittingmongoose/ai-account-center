
const at = (minutes) => new Date(Date.parse('2026-11-01T15:00:00Z') + minutes * 60_000).toISOString();

const quota = (key, label, used, minutes) => ({
	key, label, usedPercent: used, remainingPercent: 100 - used,
	resetAt: at(90), windowMinutes: minutes,
});

const account = (id, provider, email, plan, extra = {}) => ({
	id, provider, providerLabel: provider, label: email, email, plan,
	platform: 'ubuntu', host: 'ubuntu', source: 'fixture', status: 'ok', message: null,
	fetchedAt: at(-2), sampledAt: at(-2), isActive: false, hidden: false, trayHidden: false,
	windows: [], capabilities: {}, signInNeeded: [], ...extra,
});

const FIXTURE = {
	schemaVersion: 1,
	updatedAt: at(-1),
	accounts: [
		account('claude-1', 'claude', 'one@example.invalid', 'max', {
			windows: [quota('five_hour', 'Five-hour usage', 41, 300), quota('seven_day', 'Weekly usage', 22, 10080), quota('seven_day_fable', 'Weekly Fable usage', 9, 10080)],
		}),
		account('claude-2', 'claude', 'two@example.invalid', 'pro', {
			windows: [quota('five_hour', 'Five-hour usage', 61, 300), quota('seven_day', 'Weekly usage', 33, 10080)],
		}),
		account('codex-1', 'codex', 'one@example.invalid', 'plus', {
			isActive: true,
			windows: [quota('five_hour', '5h', 55, 300), quota('seven_day', 'week', 44, 10080)],
		}),
		account('codex-2', 'codex', 'two@example.invalid', 'pro', {
			windows: [quota('five_hour', '5h', 12, 300), quota('seven_day', 'week', 31, 10080)],
		}),
		account('codex-3', 'codex', 'three@example.invalid', 'free', {
			windows: [quota('seven_day', 'week', 88, 10080)],
		}),
		account('antigravity-1', 'antigravity', 'one@example.invalid', 'pro', {
			windows: [
				quota('gemini-5h', 'Gemini Models · 5-hour', 3, 300), quota('gemini-weekly', 'Gemini Models · Weekly', 12, 10080),
				quota('3p-5h', 'Claude and GPT models · 5-hour', 66, 300), quota('3p-weekly', 'Claude and GPT models · Weekly', 71, 10080),
				quota('argon-weekly', 'Gemini 4 Argon · Weekly', 98.8, 10080),
			].map((w, i) => ({ ...w, poolId: ['gemini', 'gemini', 'claude-gpt', 'claude-gpt', 'argon'][i], poolLabel: ['Gemini Models', 'Gemini Models', 'Claude and GPT models', 'Claude and GPT models', 'Gemini 4 Argon'][i] })),
			antigravityPlan: { class: 'pro', quotaPolicy: 'five-hour-weekly', models: ['gemini'], thirdPartyModels: true, creditsOverage: true },
		}),
		account('antigravity-2', 'antigravity', 'two@example.invalid', 'free', {
			windows: [quota('gemini-weekly', 'Gemini Models · Weekly', 44, 10080), quota('3p-weekly', 'Claude and GPT models · Weekly', 8, 10080)]
				.map((w, i) => ({ ...w, poolId: ['party-gemini', 'party-3p'][i], poolLabel: ['Gemini Models', 'Claude and GPT models'][i] })),
			antigravityPlan: { class: 'free', quotaPolicy: 'weekly', models: ['gemini'], thirdPartyModels: false },
		}),
		account('cursor-1', 'cursor', 'one@example.invalid', 'premium', {
			windows: [quota('plan-reported', 'Grok and Composer', 90.34, 43200)],
		}),
	],
	settings: {
		refreshIntervalSeconds: 60, visibilityAvailable: true,
		hiddenProviders: [], hiddenAccountIds: [], trayHiddenProviders: [], trayHiddenAccountIds: [],
	},
};

const FALLBACK_FAILURE = 'Codex logins could not be checked on these fallback computers: Nas1, Lab (lab-b).';
const FALLBACK_DASHBOARD = {
	...FIXTURE,
	accounts: [
		FIXTURE.accounts.find((a) => a.id === 'codex-1'),
		account('codex-fail', 'codex', 'two@example.invalid', 'plus', {
			source: 'Codex T3 login on Ubuntu', status: 'unavailable', message: FALLBACK_FAILURE, fetchedAt: null, sampledAt: null,
		}),
	],
};
const FALLBACK_POSES = [
	{ name: '402', viewport: { width: 402, height: 812 }, phone: true },
	{ name: '382', viewport: { width: 382, height: 580 }, phone: true, screen: { width: 466, height: 678 } },
	{ name: '1360', viewport: { width: 1360, height: 900 } },
];

const measureFallbackRow = (message) => {
	const row = document.querySelector('.route:not([hidden]) .acc-item[data-row="codex-fail"]');
	if (!row) return { missing: true };
	const holder = [...row.querySelectorAll('.acc-state span')].find((el) => el.textContent === message);
	if (!holder) return { missing: 'message', state: row.querySelector('.acc-state')?.textContent ?? null };
	const box = (el) => { const r = el.getBoundingClientRect(); return { left: r.left, right: r.right, top: r.top, bottom: r.bottom }; };
	const overlap = (a, b) => Math.max(0, Math.min(a.right, b.right) - Math.max(a.left, b.left)) * Math.max(0, Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top));
	const lines = [...holder.getClientRects()].map((r) => ({ left: r.left, right: r.right, top: r.top, bottom: r.bottom }));
	const rowBox = box(row.querySelector('.acc-row') ?? row);
	const toggles = [...row.querySelectorAll('.acc-sw .tg')].filter((el) => el.getClientRects().length).map(box);
	const source = row.querySelector('.acc-src');
	return {
		wraps: getComputedStyle(holder).whiteSpace !== 'nowrap',
		pastRow: Math.round(Math.max(...lines.map((l) => l.right)) - rowBox.right),
		overToggles: Math.round(lines.reduce((sum, line) => sum + toggles.reduce((n, sw) => n + overlap(line, sw), 0), 0)),
		overSource: source ? Math.round(lines.reduce((sum, line) => sum + [...source.getClientRects()].reduce((n, piece) => n + overlap(line, piece), 0), 0)) : 0,
		lines: lines.length,
		docScroll: document.documentElement.scrollWidth,
		vw: innerWidth,
	};
};

const WIDTHS = [1920, 1710, 1600, 1430, 1360, 1280, 1160, 1024, 900, 780];

const EMPTY_REGISTRY = { providers: [], accounts: [], jobs: [], trash: [] };
const FIXTURE_IDS = FIXTURE.accounts.map((a) => a.id);

async function openAccounts(t) {
	await t.app.stub('/api/accounts/dashboard', FIXTURE);
	await t.app.stub('/api/accounts/registry', EMPTY_REGISTRY);
	await t.app.noResets();
	await t.app.open({ page: 'accounts' });
	await t.until('the Accounts page is drawn from the dashboard', () => document.querySelectorAll('.route:not([hidden]) .acc-item[data-row]').length >= 3, null, { timeout: 45000, hard: true });
}

async function warmCopiesDone(t) {
	await t.page.waitForFunction(() => performance.now() > 4300, null, { timeout: 15000 });
	await t.page.evaluate(async () => {
		const pages = ['/', '/app/home', '/app/analytics', '/app/accounts', '/app/status', '/app/scoreboard'];
		for (let i = 0; i < 100 && !pages.every((p) => performance.getEntriesByName(location.origin + p).length); i++)
			await new Promise((done) => setTimeout(done, 100));
	});
}

const rectOf = (t, selector) => t.page.evaluate((sel) => {
	const el = document.querySelector(sel);
	if (!el) return null;
	el.scrollIntoView({ block: 'center', inline: 'nearest' });
	const r = el.getBoundingClientRect();
	return { x: r.x, y: r.y, width: r.width, height: r.height };
}, selector);

async function noSideways(t, name) {
	const r = await t.page.evaluate(() => {
		const w = innerWidth;
		const bad = [...document.querySelectorAll('.route:not([hidden]) button, .route:not([hidden]) .acc-item, .details')]
			.filter((el) => el.getClientRects().length > 0)
			.map((el) => ({ el, r: el.getBoundingClientRect() }))
			.filter(({ r }) => r.width > 0 && (r.x < -1 || r.right > w + 1))
			.map(({ el, r }) => `${el.className || el.tagName} ${Math.round(r.x)}..${Math.round(r.right)} of ${w}`);
		return { scroll: document.documentElement.scrollWidth <= w + 1, bad: bad.slice(0, 6) };
	});
	return t.check(name, r.scroll && r.bad.length === 0, JSON.stringify(r));
}

async function closeDetails(t) {
	await t.page.keyboard.press('Escape');
	await t.until('Details closed', () => !document.querySelector('.details'), null, { timeout: 5000 });
}

async function everyRowSurvivesItsClick(t, width) {
	const rows = await t.page.evaluate((ids) => [...document.querySelectorAll('.route:not([hidden]) .acc-item[data-row]')].map((el) => el.dataset.row).filter((id) => ids.includes(id)), FIXTURE_IDS);
	if (!rows.length) throw new Error('no account rows rendered');
	const height = t.page.viewportSize().height;
	for (const id of rows) {
		const sel = `.route:not([hidden]) .acc-item[data-row="${id}"]`;
		const before = await rectOf(t, sel);
		await t.page.click(`${sel} .acc-email`);
		await t.page.waitForSelector('.details', { timeout: 10000 });
		await t.page.waitForTimeout(250);
		const after = await t.page.evaluate((s) => { const r = document.querySelector(s).getBoundingClientRect(); return { x: r.x, y: r.y, width: r.width, height: r.height }; }, sel);
		for (const [when, rect] of [['before', before], ['after', after]]) {
			if (!rect || rect.y + rect.height < 0 || rect.y > height) throw new Error(`${id} ${when} the click went off the page at ${width}: ${JSON.stringify(rect)}`);
		}
		await noSideways(t, `${width}: nothing past the edge with Details open for ${id}`);
		await closeDetails(t);
	}
}

export const tests = {
	async 'provider clicks keep the page on screen'(t) {
		for (const width of WIDTHS) {
			await t.viewport(width, 1080);
			await openAccounts(t);
			await t.step(`${width}: every account row survives its own click`, () => everyRowSurvivesItsClick(t, width));
			await t.audit(`accounts ${width}`);
			await t.snap(`accounts-clicks-${width}`);
			await warmCopiesDone(t);
		}
		await t.viewport(1920, 1080);
	},

	async 'provider header switches keep the page on screen'(t) {
		await t.viewport(1920, 1080);
		await openAccounts(t);
		const height = t.page.viewportSize().height;
		for (const probe of ['show:claude', 'tray:claude', 'show:codex']) {
			await t.step(probe, async () => {
				const sel = `.route:not([hidden]) [data-probe="${probe}"]`;
				const rect = await rectOf(t, sel);
				if (!rect) throw new Error(`no switch ${probe}`);
				await t.page.click(sel);
				await t.page.waitForTimeout(400);
				const after = await rectOf(t, sel);
				if (after && (after.y < 0 || after.y + after.height > height)) throw new Error(`${probe} was pushed off the page by its own click: ${JSON.stringify({ rect, after })}`);
				await noSideways(t, `nothing past the edge after ${probe}`);
				await t.page.click(sel);
				await t.page.waitForTimeout(400);
			});
		}
		await t.snap('accounts-clicks-switches');
	},

	async 'provider clicks keep the phone page on screen'(t) {
		await t.newContext({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 1, isMobile: true, hasTouch: true });
		await openAccounts(t);
		await t.visible('.tabbar a[href="/app/accounts"]', 'the Accounts tab');
		await t.step('390: every account row survives its own click', () => everyRowSurvivesItsClick(t, 390));
		await t.audit('accounts 390');
		await t.snap('accounts-clicks-390');
	},

	async 'a Codex fallback failure message wraps inside its row and clears the toggles'(t) {
		for (const pose of FALLBACK_POSES) {
			await t.step(pose.name, async () => {
				await t.newContext({
					viewport: pose.viewport, deviceScaleFactor: 1, serviceWorkers: 'block',
					...(pose.phone ? { isMobile: true, hasTouch: true } : {}),
					...(pose.screen ? { screen: pose.screen } : {}),
				});
				await t.app.stub('/api/accounts/dashboard', FALLBACK_DASHBOARD);
				await t.app.stub('/api/accounts/registry', EMPTY_REGISTRY);
				await t.app.noResets();
				await t.app.open({ page: 'accounts' });
				await t.until('the failed Codex row is drawn', () => !!document.querySelector('.route:not([hidden]) .acc-item[data-row="codex-fail"] .acc-state'), null, { timeout: 45000, hard: true });
				await t.page.waitForTimeout(500);
				const m = await t.page.evaluate(measureFallbackRow, FALLBACK_FAILURE);
				await t.check(`${pose.name}: the whole failure message is shown in the state`, !m.missing, JSON.stringify(m));
				await t.check(`${pose.name}: the failure message wraps`, m.wraps === true, JSON.stringify(m));
				await t.check(`${pose.name}: the failure message ends inside its row`, m.pastRow <= 1, JSON.stringify(m));
				await t.check(`${pose.name}: the failure message never runs under the Dashboard and Tray toggles`, m.overToggles === 0, JSON.stringify(m));
				await t.check(`${pose.name}: the failure message does not cover the source`, m.overSource === 0, JSON.stringify(m));
				await t.check(`${pose.name}: no sideways scroll`, m.docScroll <= m.vw + 1, JSON.stringify(m));
				await t.crop(`L1-codex-fallback-${pose.name}`, '.route:not([hidden]) .acc-item[data-row="codex-fail"]', `At ${pose.name} px: the Codex row reads Unavailable, then the fallback failure message wrapped over lines inside the row, clear of the Dashboard and Tray toggles. Synthetic data only.`);
			});
		}
	},
};
