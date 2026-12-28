import { fakeServer, serve, changes, at } from '../accounts-fixture.mjs';

const DAY = 24 * 60;
const quota = (key, label, used, minutes, reset) => ({ key, label, usedPercent: used, remainingPercent: 100 - used, resetAt: at(reset), windowMinutes: minutes });
const grantWindow = (n, state, left, days, clears) => ({ key: `reset_credit_${state}_grant_${n}`, label: `x ${n}`, kind: 'balance', unit: 'resets', remaining: left, limit: 1, used: 1 - left, expiresAt: at(days * DAY), clears });
const account = (id, provider, email, windows, extra = {}) => ({
	id, provider, providerLabel: provider, label: email, email, plan: 'max', platform: 'windows', host: 'windows', source: 'fixture', status: 'cached',
	message: 'Showing the last successful reading; live usage is unavailable.', fetchedAt: at(-1), sampledAt: at(-1), isActive: false, hidden: false,
	trayHidden: false, windows, capabilities: {}, signInNeeded: [], ...extra,
});
const CLAUDE = account('claude:one', 'claude', 'one.claude@example.invalid', [
	quota('seven_day', 'Weekly usage', 84, 10080, 6 * DAY),
	quota('five_hour', '5-hour usage', 11, 300, 120),
	{ key: 'reset_credits_available', label: 'Rate-limit resets available', kind: 'balance', unit: 'resets', remaining: 2 },
	grantWindow(1, 'available', 1, 29, ['five_hour', 'seven_day', 'seven_day_overage_included']),
	grantWindow(2, 'available', 1, 34, ['seven_day', 'seven_day_overage_included']),
	grantWindow(3, 'used', 0, 118, ['seven_day_overage_included']),
	{ key: 'extra_usage', label: 'Extra usage', kind: 'extra_usage', enabled: false },
], { plan: 'pro', capabilities: { claudeProfileId: 'one', claudePlatforms: ['windows'] } });
const CLAUDE_TWO = account('claude:two', 'claude', 'two.claude@example.invalid', CLAUDE.windows, { plan: 'pro', capabilities: { claudeProfileId: 'two', claudePlatforms: ['windows'] } });
const ZAI = account('zai:z1', 'zai', 'zai.coding.plan@example.invalid', [
	quota('five_hour', 'Five-hour usage', 27, 300, 120),
	{ key: 'reset-packs-5h', label: '5-hour reset packs', kind: 'balance', unit: 'packs', remaining: 2, used: 1, limit: 3, expiresAt: at(3 * DAY) },
]);
const QWEN = account('qwen:q1', 'qwen', 'qwen.token.plan@example.invalid', [quota('monthly', 'Monthly usage', 41, 43200, 15000)]);
const BANKED_CODEX = account('codex:banked', 'codex', 'banked.codex@example.invalid', [
	quota('primary', '5-hour usage', 25, 300, 120),
	{ key: 'banked_resets', label: 'Banked resets', kind: 'balance', unit: 'resets', remaining: 5_000_000_000 },
], { plan: 'plus' });
const BANKED_ANTIGRAVITY = account('antigravity:profile:one', 'antigravity', 'banked.antigravity@example.invalid', [
	quota('gemini-weekly', 'Gemini weekly', 82, 10080, 3 * DAY),
	{ key: 'banked_resets', label: 'Banked resets', kind: 'balance', unit: 'resets', remaining: 3 },
], { plan: 'ultra', platform: 'ubuntu', host: 'ubuntu', capabilities: { antigravityProfileId: 'one' } });
const DASHBOARD = {
	schemaVersion: 1, updatedAt: at(-1), accounts: [CLAUDE, ZAI, QWEN],
	providers: ['claude', 'codex', 'antigravity', 'cursor', 'muse', 'kimi-code', 'qwen', 'zai', 'opencode-go'].map((id) => ({ id, accountCount: id === 'claude' || id === 'zai' || id === 'qwen' ? 1 : 0, signIn: { available: true }, capabilities: {} })),
	settings: { refreshIntervalSeconds: 60, hiddenProviders: [], hiddenAccountIds: [], trayHiddenProviders: [], trayHiddenAccountIds: [] },
};

const KEY = (c) => c.repeat(64);
const MS = (days) => Date.now() + days * 86_400_000;
const grant = (key, kind, label, left, days, claimable, reason = null, words = null) => ({
	grantKey: key, kind, label, refillsText: { full: 'Refills your 5-hour and weekly allowances.', unknown: 'AAC does not know what this refills yet.' }[kind] ?? 'Refills your weekly allowance.',
	providerWords: words, resetsLeft: left, expiresAtMs: days === null ? null : MS(days), claimable, claimBlockedReason: reason,
});
const inventory = (spent = false, pending = null) => ({
	status: 'ok', observedAtMs: Date.now(), sourceAgeMs: 900, pendingAttempt: pending,
	grants: [
		grant(KEY('a'), 'full', 'Full reset', spent ? 0 : 1, 29, !spent),
		grant(KEY('b'), 'weekly', 'Weekly reset', 1, 34, true),
		grant(KEY('c'), 'fable', 'Fable reset', 1, 118, true),
		grant(KEY('d'), 'unknown', 'Other reset', 1, 40, false, 'unknown-grant-kind', 'seven_day_opus'),
	],
	history: spent ? [
		{ sequence: '1', atMs: Date.now() - 5000, event: 'attempt', targetHash: KEY('e'), outcome: 'claimed-unconfirmed', details: { kind: 'full', idempotencyHash: KEY('f') } },
		{ sequence: '2', atMs: Date.now() - 4000, event: 'verification', targetHash: KEY('e'), outcome: 'claimed', details: { kind: 'full', idempotencyHash: KEY('f') } },
	] : [],
});

function resetServer({ claim = 'claimed', emptyWeekly = false, confirmMs = 120_000, two = false, checkGate = null, claimGate = null, onHint = null, zaiLocal = false, largeCodex = false, readRefusal = null, readEvidence = false, claudeAccount = null, zaiAccount = null, history = false, codexRefusal = 'fixture-reading-only', zaiRefusal = null, unsampledCodex = false, readHold = null, more = [] } = {}) {
	const server = fakeServer();
	const r = { spent: false, pending: null, claim };
	const stats = { liveGets: 0, hintGets: 0 };
	const accounts = DASHBOARD.accounts.map((a) => (a === CLAUDE && claudeAccount ? claudeAccount(structuredClone(a)) : a === ZAI && zaiAccount ? zaiAccount(structuredClone(a)) : a));
	if (two) accounts.push(CLAUDE_TWO);
	accounts.push(...more);
	if (largeCodex) accounts.push(unsampledCodex ? { ...BANKED_CODEX, sampledAt: null } : BANKED_CODEX);
	const dashboard = {
		...DASHBOARD,
		accounts: emptyWeekly ? accounts.map((account) => account.id === CLAUDE.id ? {
			...account,
			windows: account.windows.map((window) => window.key === 'seven_day'
				? { ...window, usedPercent: 0, remainingPercent: 100 } : window),
		} : account) : accounts,
		providers: DASHBOARD.providers.map((p) => ({ ...p, accountCount: accounts.filter((a) => a.provider === p.id).length })),
	};
	const canonicalAccountKey = KEY('7');
	const confirmationKey = KEY('2');
	let expiresAtMs = null;
	let revision = 1;
	let latestAttempt = history ? {
		attemptKey: KEY('9'), attemptOrder: '1', pending: false, providerSuccess: true, outcome: 'claimed', verification: 'confirmed',
		windows: [{ id: 'seven_day', usedPercent: 3 }, { id: 'five_hour', usedPercent: 0 }],
	} : null;

	const evidence = () => ({
		canonicalAccountKey, revision: String(revision), latestAttempt,
		pendingAttempts: r.pending ? [{ attemptKey: r.pending, attemptOrder: '1' }] : [],
		claimTokens: (expiresAtMs && expiresAtMs > Date.now()) ? { untilMs: expiresAtMs, tokenKeys: [confirmationKey] } : { untilMs: null, tokenKeys: [] },
	});
	const receipt = (pending, weekly = 0) => {
		r.pending = pending ? KEY('9') : null;
		r.spent = !pending;
		latestAttempt = {
			attemptKey: KEY('9'), attemptOrder: '1', pending, providerSuccess: true,
			outcome: pending ? 'claimed-unconfirmed' : 'claimed',
			verification: pending ? 'unconfirmed' : 'confirmed',
			windows: pending ? [] : [{ id: 'seven_day', usedPercent: weekly }, { id: 'five_hour', usedPercent: 0 }],
			...(pending ? {} : { unobservedWindows: ['seven_day_overage_included'] }),
		};
		revision++;
		return { ...latestAttempt, evidence: evidence() };
	};
	const json = (status, payload) => ({ status, contentType: 'application/json', body: JSON.stringify(payload) });
	server.routes.unshift(
		['GET', /^\/api\/accounts\/dashboard$/, () => json(200, dashboard)],
		['GET', /^\/api\/accounts\/registry$/, () => json(200, {
			providers: [], jobs: [], trash: [],
			accounts: dashboard.accounts.map((a) => ({ id: a.id, provider: a.provider, actions: { remove: true, signInAgain: true, replaceKey: true, recheck: true }, removeRefusal: null })),
		})],
		['GET', /^\/api\/accounts\/preferences$/, () => json(200, {})],
		['GET', /^\/api\/(?:(?:antigravity|codex)\/profiles|claude\/desktop-profiles)$/, () => json(200, { schemaVersion: 1, hostId: 'ubuntu', profiles: [] })],
		['GET', /^\/api\/accounts\/codex%3Abanked\/reset-claims$/, () =>
			json(200, { status: 'unavailable', reason: codexRefusal, grants: [] })],
		['GET', /^\/api\/accounts\/zai%3Az1\/reset-claims$/, () => json(200, zaiLocal ? {
			status: 'ok', observedAtMs: Date.now(), canonicalAccountKey: KEY('6'), bindingRevision: '1',
			grants: [
				{ ...grant(KEY('e'), 'weekly', 'Weekly reset pack', 1, 12, false, 'claim-unproven'),
					refillsText: 'Starts a new 7-day week and clears the 5-hour window. The monthly limit stays as it is.' },
				grant(KEY('f'), 'unknown', 'Other reset', 1, 16, false, 'unknown-grant-kind', '5-hour reset pack'),
			],
		} : { status: 'unavailable', reason: zaiRefusal ?? 'provider-read-only', grants: [] })],
		['GET', /^\/api\/accounts\/claude%3Aone\/reset-claims$/, async (_body, _m, meta) => {
			if (meta?.hintOnly) {
				stats.hintGets++;
				if (expiresAtMs && expiresAtMs <= Date.now()) { expiresAtMs = null; revision++; }
				if (r.spent) {
					return json(200, {
						status: 'ledger',
						pendingAttempt: r.pending,
						grants: [],
						history: inventory(true, null).history,
						canonicalAccountKey,
						bindingRevision: '1',
						evidence: evidence(),
					});
				}
				return json(200, { ...inventory(false, r.pending), canonicalAccountKey, bindingRevision: '1', evidence: evidence() });
			}
			stats.liveGets++;
			if (readHold?.gate) await readHold.gate;
			if (readRefusal) {
				return json(200, readEvidence
					? { status: 'unavailable', reason: readRefusal, grants: [], history: [], canonicalAccountKey, bindingRevision: '1', evidence: evidence() }
					: { status: 'unavailable', reason: readRefusal, grants: [] });
			}
			if (expiresAtMs && expiresAtMs <= Date.now()) { expiresAtMs = null; revision++; }
			const current = inventory(r.spent, r.pending);
			if (emptyWeekly) {
				current.grants = current.grants.map((g) => g.claimable
					? { ...g, claimable: false, claimBlockedReason: 'no-weekly-usage' } : g);
			}
			return json(200, { ...current, canonicalAccountKey, bindingRevision: '1', evidence: evidence() });
		}],
		['POST', /^\/api\/accounts\/claude%3Aone\/reset-claims\/prepare$/, (body) => {
			expiresAtMs = Date.now() + confirmMs;
			revision++;
			onHint?.('prepare');
			return json(200, {
				account: { label: 'Claude: fresh.label@example.invalid (Pro)' },
				confirmationToken: KEY('1'), confirmationKey, expiresAtMs, evidence: evidence(),
				grant: inventory().grants.find((g) => g.grantKey === body.grantKey),
				costText: 'Spends one selected reset. This cannot be undone.',
			});
		}],
		['POST', /^\/api\/accounts\/claude%3Aone\/reset-claims$/, async (body) => {
			if (r.claim === 'rate-limited-409') {
				return json(409, {
					code: 'reset-state-unavailable', action: 'check-again', reason: 'rate-limited',
					sent: false, evidence: evidence(),
				});
			}
			expiresAtMs = null;
			revision++;
			if (r.claim === 'not-sent-rate-limited') {
				latestAttempt = {
					attemptKey: KEY('9'), attemptOrder: '1', pending: false, providerSuccess: false,
					outcome: 'not-sent', verification: 'unconfirmed', refusalReason: 'rate-limited', windows: [],
				};
				return json(200, { ...latestAttempt, evidence: evidence() });
			}
			if (r.claim === 'already-used') {
				latestAttempt = {
					attemptKey: KEY('9'), attemptOrder: '1', pending: false, providerSuccess: false,
					outcome: 'already-used', verification: 'unconfirmed', windows: [],
				};
				return json(200, { ...latestAttempt, evidence: evidence() });
			}
			if (body.confirmationToken !== KEY('1') || r.claim === 'expired') {
				return json(409, {
					code: 'reset-state-unavailable', action: 'check-again', reason: 'confirmation-invalid',
					sent: false, evidence: evidence(),
				});
			}
			if (claimGate) {
				r.pending = KEY('9');
				latestAttempt = {
					attemptKey: KEY('9'), attemptOrder: '1', pending: true, providerSuccess: false,
					outcome: 'claimed-unconfirmed', verification: 'unconfirmed', windows: [],
				};
				revision++;
				onHint?.('begin');
				await claimGate;
			}
			const answer = receipt(r.claim === 'unconfirmed');
			onHint?.('finish');
			return json(200, answer);
		}],
		['POST', /^\/api\/accounts\/claude%3Aone\/reset-claims\/check$/, async () => {
			if (checkGate) await checkGate;
			return json(200, receipt(false, 3));
		}],
		...(two ? [[
			'GET', /^\/api\/accounts\/claude%3Atwo\/reset-claims$/, () => json(200, {
				...inventory(false, KEY('9')),
				canonicalAccountKey: KEY('8'), bindingRevision: '1',
				evidence: {
					canonicalAccountKey: KEY('8'), revision: '1',
					latestAttempt: {
						attemptKey: KEY('9'), attemptOrder: '1', pending: true, providerSuccess: true,
						outcome: 'claimed-unconfirmed', verification: 'unconfirmed', windows: [],
					},
					pendingAttempts: [{ attemptKey: KEY('9'), attemptOrder: '1' }],
					claimTokens: { untilMs: null, tokenKeys: [] },
				},
			}),
		]] : []),
	);
	return { server, r, stats };
}

function antigravityServer() {
	const { server } = resetServer({ more: [BANKED_ANTIGRAVITY] });
	const path = `/api/accounts/${encodeURIComponent(BANKED_ANTIGRAVITY.id)}/reset-claims`;
	const r = { attempt: null, gone: false, revision: 1, tokenUntilMs: null };
	const weekly = () => ({ ...grant(KEY('a'), 'banked', 'Invented weekly reset', 1, 9, true), refillsText: 'Refills the eligible Antigravity usage windows.', refills: 'Gemini weekly' });
	const early = () => ({ ...grant(KEY('b'), 'banked', 'Invented five-hour reset', 2, 20, false, 'usage-below-threshold'), refillsText: 'Refills the eligible Antigravity usage windows.', refills: 'Claude and GPT 5-hour' });
	const evidence = () => ({
		canonicalAccountKey: KEY('5'), revision: String(r.revision), latestAttempt: r.attempt,
		pendingAttempts: r.attempt?.pending ? [{ attemptKey: r.attempt.attemptKey, attemptOrder: '1' }] : [],
		claimTokens: r.tokenUntilMs ? { untilMs: r.tokenUntilMs, tokenKeys: [KEY('2')] } : { untilMs: null, tokenKeys: [] },
	});
	const settle = (attempt) => {
		r.attempt = { attemptKey: KEY('9'), attemptOrder: '1', providerSuccess: false, verification: 'unconfirmed', windows: [], ...attempt };
		r.tokenUntilMs = null;
		r.revision++;
		return { ...r.attempt, evidence: evidence() };
	};
	const json = (payload) => ({ status: 200, contentType: 'application/json', body: JSON.stringify(payload) });
	const on = (tail) => new RegExp(`^${path}${tail}$`);
	server.routes.unshift(
		['GET', on(''), () => json({
			status: 'ok', observedAtMs: Date.now(), sourceAgeMs: 900, canonicalAccountKey: KEY('5'), bindingRevision: '1', history: [],
			pendingAttempt: r.attempt?.pending ? r.attempt.attemptKey : null, grants: r.gone ? [early()] : [weekly(), early()], evidence: evidence(),
		})],
		['POST', on('/prepare'), () => {
			r.tokenUntilMs = Date.now() + 120_000;
			r.revision++;
			return json({
				account: { label: 'Antigravity: banked.antigravity@example.invalid (Ultra)' }, confirmationToken: KEY('1'), confirmationKey: KEY('2'),
				expiresAtMs: r.tokenUntilMs, grant: weekly(), costText: 'Spends one selected reset. This cannot be undone.', evidence: evidence(),
			});
		}],
		['POST', on(''), () => json(settle({ pending: true, outcome: 'claimed-unconfirmed' }))],
		['POST', on('/check'), () => {
			r.gone = true;
			return json(settle({ pending: false, outcome: 'already-used', answerLost: true }));
		}],
	);
	return server;
}

function fakeHintSocket() {
	const sockets = [];
	window.__hints = {
		sockets,
		open() { for (const s of sockets) s.onopen && s.onopen({}); },
		send(text) { for (const s of sockets) s.onmessage && s.onmessage({ data: text }); },
	};
	window.WebSocket = class {
		constructor(url) { this.url = url; this.closed = false; sockets.push(this); }
		close() { this.closed = true; }
		send() {}
	};
}

async function serveResetsOn(t, page, server, tab = 'A') {
	await serve({ page, app: t.app }, server);
	await page.route((u) => /\/reset-claims/.test(new URL(u).pathname), async (route) => {
		const url = new URL(route.request().url());
		const hintOnly = route.request().headers()['x-aac-reset-hint'] === '1';
		for (const [method, re, answer] of server.routes) {
			const m = url.pathname.match(re);
			if (route.request().method() === method && m) {
				let body = {};
				try { body = route.request().postData() ? JSON.parse(route.request().postData()) : {}; } catch {}
				server.s.requests.push({ method, path: url.pathname, body, hintOnly, tab });
				return route.fulfill(await answer(body, m, { hintOnly, tab }));
			}
		}
		server.s.requests.push({ method: route.request().method(), path: url.pathname, body: null, hintOnly, tab, aborted: true });
		return route.abort();
	});
}

async function serveResets(t, server) {
	await serveResetsOn(t, t.page, server, 'A');
}

async function open(t, server, { width = 1440, height = 900, phone = false, duo = false, safe = '' } = {}) {
	await t.newContext({ viewport: { width, height }, ...(duo ? { screen: { width: 466, height: 678 } } : {}), ...(phone ? { isMobile: true, hasTouch: true } : {}), deviceScaleFactor: 1, serviceWorkers: 'block' });
	await t.app.signIn();
	await serveResets(t, server);
	await t.goto(`/app/accounts?e2e${safe ? `&safe=${safe}` : ''}`, { settleMs: 300 });
	await t.until('Accounts drawn', () => document.querySelectorAll('.prov[data-provider]').length >= 9, null, { timeout: 45000, hard: true });
}

async function openDetails(t, id) {
	await t.page.click(`.acc-item[data-row="${id}"] .acc-email`);
	await t.until('Details open', (want) => !!document.querySelector('.details [data-probe="resets"]') && document.querySelector('.details')?.getAttribute('aria-label')?.length > 0, id, { timeout: 10000 });
}

const resetRequests = (server) => server.s.requests.filter((q) => q.path.includes('/reset-claims'));
const claims = (server) => resetRequests(server).filter((q) => q.method === 'POST' && /\/reset-claims$/.test(q.path));
const tableRows = (t) => t.page.evaluate(() => [...document.querySelectorAll('.details .resets-table tbody tr')].map((tr) => ({
	probe: tr.dataset.probe, spent: tr.classList.contains('spent'), text: tr.innerText.replace(/\s+/g, ' ').trim(), button: !!tr.querySelector('[data-probe="reset-use"]'),
})));
const PARTIAL = 'Reset confirmed from the limits AAC could check. No comparable reading for Fable included usage.';
const sampleAge = (t, sampledAt) => t.page.evaluate((ms) => {
	const delta = Math.max(0, Date.now() - ms);
	const minutes = Math.floor(delta / 60_000);
	const hours = Math.floor(minutes / 60);
	const days = Math.floor(hours / 24);
	if (delta < 10_000) return 'just now';
	if (days >= 1) return `${days}d ${hours % 24}h ago`;
	if (hours >= 1) return `${hours}h ${minutes % 60}m ago`;
	return `${Math.max(1, minutes)}m ago`;
}, Date.parse(sampledAt));

export const tests = {
	async 'resets: stale Claude, stale Codex and local Z.ai grants are last reported with the reading time, never ready'(t) {
		const STALE = 'Resets can\'t be used from here.';
		for (const c of [
			{ name: 'stale Claude', id: 'claude:one', opts: { readRefusal: 'stale-inventory' }, why: STALE,
				lead: '2 rate-limit resets left when last reported.', words: ['Last reported', 'Last reported', 'Used'] },
			{ name: 'stale Codex', id: BANKED_CODEX.id, opts: { largeCodex: true, codexRefusal: 'stale-inventory' }, why: STALE,
				lead: '5000000000 rate-limit resets left when last reported.', words: ['Last reported'] },
			{ name: 'local Z.ai', id: 'zai:z1', opts: { zaiRefusal: 'reset-inventory-unavailable' }, why: 'Z.ai reset pack inventory is unavailable.',
				lead: '2 reset packs left when last reported.', words: ['Last reported', 'Used'] },
			{ name: 'unsampled stale Codex', id: BANKED_CODEX.id, opts: { largeCodex: true, codexRefusal: 'stale-inventory', unsampledCodex: true }, why: STALE,
				lead: '5000000000 rate-limit resets left when last reported.', words: ['Last reported'], unsampled: true },
		]) {
			await t.step(c.name, async () => {
				const { server } = resetServer(c.opts);
				await open(t, server);
				await openDetails(t, c.id);
				const section = '.details [data-probe="resets"]';
				await t.until(`${c.name}: the inventory refusal is shown`,
					([sel, why]) => document.querySelector(sel)?.innerText.includes(why),
					[section, c.why], { timeout: 10000 });
				const seen = await t.page.evaluate((sel) => ({
					reading: document.querySelector('.details [data-probe="details-reading"] .fg-cap .end')?.textContent.trim() ?? '',
					head: document.querySelector(`${sel} .fg-cap .end`)?.textContent.trim() ?? '',
					lead: document.querySelector(`${sel} .fg-sum b`)?.textContent.trim() ?? '',
					text: document.querySelector(sel)?.innerText ?? '',
				}), section);
				if (c.unsampled) {
					await t.equal(`${c.name}: the reading has no sampled time`, seen.reading, 'Never sampled');
					await t.equal(`${c.name}: the head says the time is unknown`, seen.head, 'Last reported, time unknown');
				} else {
					await t.check(`${c.name}: the reading carries a sampled time`, /\d:\d\d/.test(seen.reading), seen.reading);
					await t.equal(`${c.name}: the head shows the last-reported time`, seen.head, `Last reported ${seen.reading}`);
				}
				await t.equal(`${c.name}: the summary counts what was last reported`, seen.lead, c.lead);
				await t.check(`${c.name}: no head, summary or row calls a stale grant ready`,
					!/ready/i.test(seen.head) && !/ready/i.test(seen.lead) && !/\bReady\b/.test(seen.text), JSON.stringify(seen));
				const rows = await tableRows(t);
				const words = await t.page.evaluate(() => [...document.querySelectorAll('.details .resets-table tbody tr td.w')]
					.map((td) => td.firstChild?.textContent.trim() ?? ''));
				await t.equal(`${c.name}: each row's state word`, JSON.stringify(words), JSON.stringify(c.words));
				await t.check(`${c.name}: last-reported rows are list-only`, rows.every((row) => !row.button && !/ready/i.test(row.text)), JSON.stringify(rows));
				const requests = resetRequests(server);
				await t.check(`${c.name}: the refusal led to an inventory read only`,
					requests.length > 0 && requests.every((request) => request.method === 'GET'), JSON.stringify(requests));
				await t.shot(`last-reported-${c.name.replace(/\s+/g, '-').toLowerCase()}`, `${c.name}: grants shown as last reported, with the reading time. Synthetic data only.`);
			});
		}
	},

	async 'resets: retained Claude grants show their own sample time, not the newer quota reading'(t) {
		const sampledAt = at(-120);
		const liveSampledAt = at(-1);
		const { server } = resetServer({
			readRefusal: 'stale-inventory',
			claudeAccount: (a) => ({
				...a, status: 'ok', message: null, sampledAt: liveSampledAt, fetchedAt: liveSampledAt,
				windows: a.windows.map((w) => w.key.startsWith('reset_credit') ? { ...w, status: 'cached', sampledAt } : w),
			}),
		});
		await open(t, server);
		await t.page.clock.setFixedTime(new Date());
		await openDetails(t, 'claude:one');
		const section = '.details [data-probe="resets"]';
		await t.until('the Grants group says resets cannot be used from here',
			(sel) => document.querySelector(sel)?.innerText.includes("Resets can't be used from here."), section, { timeout: 10000 });
		const seen = await t.page.evaluate((sel) => ({
			reading: document.querySelector('.details [data-probe="details-reading"] .fg-cap .end')?.textContent.trim() ?? '',
			head: document.querySelector(`${sel} .fg-cap .end`)?.textContent.trim() ?? '',
			rowTimes: document.querySelectorAll(`${sel} [data-probe="reset-row-reported"]`).length,
		}), section);
		await t.check('the reading is the newer live sample',
			seen.reading.endsWith(`, ${await sampleAge(t, liveSampledAt)}`), `${seen.reading}; the reading was taken ${liveSampledAt}`);
		await t.check('the Grants head is not the quota reading time', seen.head !== `Last reported ${seen.reading}`, JSON.stringify(seen));
		await t.check('the Grants head carries the grants\' own two-hour-old sample', seen.head.endsWith(`, ${await sampleAge(t, sampledAt)}`), `${seen.head}; the sample was taken ${sampledAt}`);
		await t.equal('one shared grant sample needs no row times', seen.rowTimes, 0);
		await t.shot('grants-retained-sample', 'Retained Claude grants dated by their own two-hour-old sample under a live quota reading. Synthetic data only.');
	},

	async 'resets: a sample stamped 29 minutes before the check, as a full kit run leaves it, keeps its exact age'(t) {
		const sampledAt = at(-120 - 29);
		const liveSampledAt = at(-1 - 29);
		const claude = resetServer({
			readRefusal: 'stale-inventory',
			claudeAccount: (a) => ({
				...a, status: 'ok', message: null, sampledAt: liveSampledAt, fetchedAt: liveSampledAt,
				windows: a.windows.map((w) => w.key.startsWith('reset_credit') ? { ...w, status: 'cached', sampledAt } : w),
			}),
		});
		const zai = resetServer({ zaiAccount: (a) => ({ ...a, sampledAt, fetchedAt: at(-1) }) });
		for (const [label, server, id, probe, expected] of [['the retained Claude grants', claude.server, 'claude:one', 'resets', sampledAt], ['the live quota reading, stamped a minute before the kit loaded', claude.server, 'claude:one', 'details-reading', liveSampledAt], ['the cached remote Z.ai reading', zai.server, 'zai:z1', 'details-reading', sampledAt]]) {
			await t.step(label, async () => {
				await open(t, server);
				await t.page.clock.setFixedTime(new Date());
				await openDetails(t, id);
				const cap = `.details [data-probe="${probe}"] .fg-cap .end`;
				await t.page.waitForFunction((sel) => /ago$/.test(document.querySelector(sel)?.textContent ?? ''), cap, { timeout: 10000 });
				const text = await t.page.evaluate((sel) => document.querySelector(sel)?.textContent.trim() ?? '', cap);
				await t.check(`${label}: the page dates the sample by its own stamp`, text.endsWith(`, ${await sampleAge(t, expected)}`), `${text}; the sample was taken ${expected}`);
			});
		}
	},

	async 'resets: a retained Claude reading names its available and saved resets together'(t) {
		const { server } = resetServer({
			readRefusal: 'stale-inventory',
			claudeAccount: (a) => ({
				...a, status: 'ok', message: null, sampledAt: at(-1), fetchedAt: at(-1),
				windows: [
					...a.windows.filter((w) => !w.key.startsWith('reset_credit')),
					grantWindow(1, 'available', 1, 29, ['five_hour', 'seven_day', 'seven_day_overage_included']),
					{ ...grantWindow(2, 'saved', 2, 34, ['seven_day', 'seven_day_overage_included']), limit: 2, used: 0 },
					grantWindow(3, 'used', 0, 118, ['seven_day_overage_included']),
				].map((w) => w.key.startsWith('reset_credit') ? { ...w, status: 'cached', sampledAt: at(-120) } : w),
			}),
		});
		await open(t, server);
		await openDetails(t, 'claude:one');
		const section = '.details [data-probe="resets"]';
		await t.until('the Grants group says resets cannot be used from here',
			(sel) => document.querySelector(sel)?.innerText.includes("Resets can't be used from here."), section, { timeout: 10000 });
		await t.text(`${section} .fg-sum b`, '1 rate-limit reset available and 2 saved, not usable yet, when last reported.');
		const words = await t.page.evaluate(() => [...document.querySelectorAll('.details .resets-table tbody tr td.w')]
			.map((td) => td.firstChild?.textContent.trim() ?? ''));
		await t.equal('the rows keep their own states', JSON.stringify(words), JSON.stringify(['Last reported', 'Not yet', 'Used']));
		const rows = await tableRows(t);
		await t.check('the saved row carries its two uses', rows[1]?.text.includes('2 left'), JSON.stringify(rows));
		await t.check('every row stays list-only', rows.every((row) => !row.button), JSON.stringify(rows));
		await t.shot('grants-retained-available-and-saved', 'A retained reading with one available and two saved resets names both counts. Synthetic data only.');
	},

	async 'resets: an expiry after the report leaves the reported count as it was'(t) {
		const { server } = resetServer({
			readRefusal: 'stale-inventory',
			claudeAccount: (a) => ({
				...a, status: 'cached', sampledAt: at(-120), fetchedAt: at(-120),
				windows: a.windows.map((w) => w.key === 'reset_credit_available_grant_1' ? { ...w, expiresAt: at(-60) } : w),
			}),
		});
		await open(t, server, { width: 390, height: 844, phone: true });
		await openDetails(t, 'claude:one');
		const section = '.details [data-probe="resets"]';
		await t.until('the Grants group says resets cannot be used from here',
			(sel) => document.querySelector(sel)?.innerText.includes("Resets can't be used from here."), section, { timeout: 10000 });
		await t.text(`${section} .fg-sum b`, '2 rate-limit resets left when last reported.');
		const words = await t.page.evaluate(() => [...document.querySelectorAll('.details .resets-table tbody tr td.w')]
			.map((td) => td.firstChild?.textContent.trim() ?? ''));
		await t.equal('the grant that expired after the report says Expired now', JSON.stringify(words), JSON.stringify(['Last reported', 'Used', 'Expired']));
		const rows = await tableRows(t);
		await t.check('every row stays list-only', rows.every((row) => !row.button), JSON.stringify(rows));
		const fits = await t.page.evaluate((sel) => {
			const box = document.querySelector(sel).getBoundingClientRect();
			const table = document.querySelector(`${sel} .resets-table`).getBoundingClientRect();
			return table.right <= box.right + 0.5 && document.documentElement.scrollWidth <= innerWidth;
		}, section);
		await t.check('the Grants table fits at 390 CSS pixels', fits);
		await t.shot('grants-expired-after-report-phone', 'An expiry after the report: the count stays two, the row says Expired. Synthetic data only.');
	},

	async 'resets: a live Claude reading with no listed grants says why once and never calls usage unavailable'(t) {
		const EARLIER = 'Earlier claim results are in history; check again before using a reset.';
		for (const c of [
			{ name: 'desktop', size: {} },
			{ name: 'phone', size: { width: 390, height: 844, phone: true } },
			{ name: 'phone with claim history', size: { width: 390, height: 844, phone: true }, history: true },
		]) {
			await t.step(c.name, async () => {
				const { server } = resetServer({
					readRefusal: 'reset-inventory-unavailable',
					readEvidence: true,
					history: !!c.history,
					claudeAccount: (a) => ({
						...a, status: 'ok', message: null, sampledAt: at(-1), fetchedAt: at(-1),
						windows: a.windows.filter((w) => !w.key.startsWith('reset_credit')),
					}),
				});
				await open(t, server, c.size);
				await openDetails(t, 'claude:one');
				const section = '.details [data-probe="resets"]';
				const why = "AAC couldn't read this account's reset inventory. Resets can't be used from here.";
				await t.until(`${c.name}: the reason is shown`, ([sel, words]) => document.querySelector(sel)?.innerText.includes(words),
					[section, why], { timeout: 10000 });
				await t.page.waitForTimeout(500);
				const seen = await t.page.evaluate((sel) => ({
					details: document.querySelector('.details')?.innerText ?? '',
					lines: [...document.querySelectorAll(`${sel} .fg-sum, ${sel} .fg-line`)].map((el) => el.innerText.replace(/\s+/g, ' ').trim()),
					red: [...document.querySelectorAll(`${sel} .fg-line.w-crit`)].map((el) => (el.querySelector(':scope > span') ?? el).innerText.replace(/\s+/g, ' ').trim()),
					result: document.querySelector(`${sel} [data-probe="reset-result"]`)?.innerText.replace(/\s+/g, ' ').trim() ?? null,
					resultRed: !!document.querySelector(`${sel} [data-probe="reset-result"].w-crit`),
					check: !!document.querySelector(`${sel} [data-probe="resets-check"]`),
					state: document.querySelector('.details .dt-sub')?.innerText ?? '',
				}), section);
				await t.check(`${c.name}: the reading is live`, /Live/.test(seen.state), seen.state);
				await t.check(`${c.name}: no still-unconfirmed claim is invented`, !/still unconfirmed/i.test(seen.details), JSON.stringify(seen.lines));
				if (c.history) {
					await t.check(`${c.name}: the history line follows as guidance, not as a second red reason`,
						seen.result?.startsWith(EARLIER) && !seen.resultRed && seen.check, JSON.stringify(seen));
				} else {
					await t.check(`${c.name}: no claim line without claim history`, seen.result === null, JSON.stringify(seen.lines));
					await t.check(`${c.name}: the unread inventory note offers Check again`, seen.check, JSON.stringify(seen));
				}
				await t.check(`${c.name}: exactly one red line in the Grants group`, seen.red.length === 1 && seen.red[0] === why, JSON.stringify(seen.red));
				await t.check(`${c.name}: no "Usage is unavailable" text`, !/usage is unavailable/i.test(seen.details), JSON.stringify(seen.lines));
				const sentences = seen.lines.join(' ').split(/(?<=\.)\s+/).map((x) => x.trim()).filter(Boolean);
				const repeated = sentences.filter((x, i) => sentences.indexOf(x) !== i);
				await t.check(`${c.name}: no sentence is said twice`, repeated.length === 0, JSON.stringify(sentences));
				await t.check(`${c.name}: the reason is said in one line`, seen.lines.filter((line) => line.includes("Resets can't be used from here.")).length === 1, JSON.stringify(seen.lines));
				await t.check(`${c.name}: no grant is invented`, seen.lines[0] === 'No rate-limit resets listed.' && (await tableRows(t)).length === 0, JSON.stringify(seen.lines));
				await t.shot(`grants-live-no-grants-${c.name.replace(/\s+/g, '-')}`, `${c.name}: a live Claude reading with no listed grants says once why resets cannot be used. Synthetic data only.`);
			});
		}
	},

	async 'resets: Pro full and Fable resets are offered without a Fable reading'(t) {
		const { server } = resetServer();
		await open(t, server);
		await openDetails(t, 'claude:one');
		await t.until('the inventory replaced the reading rows', () => !!document.querySelector('.details [data-probe="reset-use"]'), null, { timeout: 10000 });
		await t.text('.details [data-probe="resets"] .fg-sum b', '3 rate-limit resets ready.');
		const rows = await tableRows(t);
		await t.check('four rows: three usable and the blocked unknown grant', rows.length === 4
			&& rows[0].button && rows[1].button && rows[2].button && !rows[3].button, JSON.stringify(rows));
		await t.check('the full reset is available on Pro', rows[0].text.includes('5-hour and weekly limits'), rows[0].text);
		const fable = rows.find((row) => row.text.includes('Fable weekly usage'));
		await t.check('a missing Fable reading still allows the Fable reset', fable?.button === true, fable?.text);
		const unknown = rows.find((row) => row.text.includes('seven_day_opus'));
		await t.check('the unknown grant shows the provider\'s words and why it cannot be used',
			unknown?.text.includes("AAC doesn't know what this refills yet; it can't be used from here"), unknown?.text);
		await t.check('opening Details read the inventory only', resetRequests(server).every((q) => q.method === 'GET'), JSON.stringify(resetRequests(server)));
		await t.visible('.details [data-probe="details-reading"]', 'Reading is its own fact group');
		await t.shot('resets-desktop', 'Resets and balances: three usable rows and the explanation for the unknown grant; Extra usage as a pair; Reading as Read from / Profile');
	},

	async 'resets: a zero weekly reading explains why there is no Use reset button'(t) {
		const { server } = resetServer({ emptyWeekly: true });
		await open(t, server);
		await openDetails(t, 'claude:one');
		const why = 'Overall weekly usage is at 0%. AAC needs weekly usage to verify this reset.';
		await t.until('the reset row explains the zero reading',
			(words) => document.querySelector('.details .resets-table')?.innerText.includes(words), why, { timeout: 10000 });
		const rows = await tableRows(t);
		await t.check('there is no Use reset button at zero weekly usage', rows.length === 4 && rows.every((row) => !row.button), JSON.stringify(rows));
		await t.check('the explanation needs no reset POST', resetRequests(server).every((q) => q.method === 'GET'));
	},

	async 'resets: the dialog asks prepare only; Escape and Cancel close it and send nothing'(t) {
		for (const dismiss of ['Escape', 'Cancel']) {
			const { server } = resetServer();
			await open(t, server);
			await openDetails(t, 'claude:one');
			await t.until('usable', () => !!document.querySelector('.details [data-probe="reset-use"]'), null, { timeout: 10000 });
			await t.page.click('.details [data-probe="reset-use"]');
			await t.until('the dialog shows', () => !!document.querySelector('[data-probe="reset-dialog"]'), null, { timeout: 5000 });
			await t.text('[data-probe="reset-dialog-account"]', 'Claude: fresh.label@example.invalid (Pro)');
			await t.check('the dialog names the cost', await t.page.evaluate(() => document.querySelector('[data-probe="reset-dialog"]').innerText.includes("You have 3 resets; this spends one and can't be undone.")));
			await t.check('prepare named the first row\'s exact grant', resetRequests(server).some((q) => q.path.endsWith('/prepare') && q.body.grantKey === KEY('a')));
			if (dismiss === 'Escape') await t.shot('resets-dialog', 'the confirmation for the full reset shows the fresh account label, cost, countdown, Cancel and Use this reset');
			if (dismiss === 'Escape') await t.page.keyboard.press('Escape');
			else await t.page.click('[data-probe="reset-dialog-cancel"]');
			await t.until(dismiss + ' closes the dialog only', () => !document.querySelector('[data-probe="reset-dialog"]') && !!document.querySelector('.details'), null, { timeout: 3000 });
			await t.check('no claim was sent', claims(server).length === 0, JSON.stringify(changes(server)));
		}
	},

	async 'resets: Use this reset sends one claim and the panel shows the verification read'(t) {
		const { server } = resetServer();
		await open(t, server);
		await openDetails(t, 'claude:one');
		await t.until('usable', () => !!document.querySelector('.details [data-probe="reset-use"]'), null, { timeout: 10000 });
		await t.page.click('.details [data-probe="reset-use"]');
		await t.until('the dialog shows', () => !!document.querySelector('[data-probe="reset-dialog-use"]'), null, { timeout: 5000 });
		const getsBeforeClaim = resetRequests(server).filter((q) => q.method === 'GET' && q.path.endsWith('/claude%3Aone/reset-claims')).length;
		await t.check('opening Details and Use reset sends one inventory GET before claim', getsBeforeClaim === 1, `GETs before claim=${getsBeforeClaim}; ${JSON.stringify(resetRequests(server).map((q) => `${q.method} ${q.path}`))}`);
		await t.page.click('[data-probe="reset-dialog-use"]');
		await t.until('the dialog closes on confirmed claim', () => !document.querySelector('[data-probe="reset-dialog"]'), null, { timeout: 5000 });
		await t.until('the result shows in place', (words) => document.querySelector('.details [data-probe="reset-result"]')?.innerText.includes(words), PARTIAL, { timeout: 5000 });
		const sent = claims(server);
		await t.check('exactly one claim, naming the chosen grant and its confirmation', sent.length === 1 && sent[0].body.grantKey === KEY('a') && sent[0].body.confirmationToken === KEY('1'), JSON.stringify(sent));
		await t.until('the fresh read shows the grant used', () => document.querySelector('.details [data-probe="resets"] .fg-sum b')?.textContent === '2 rate-limit resets ready.', null, { timeout: 5000 });
		await t.visible('.details [data-probe="reset-history"]', 'the claim is in the Reset claims history');
		await t.shot('resets-applied', 'after the claim: AAC names the unobserved Fable limit beneath the table');
	},

	async 'resets: rate-limited Claude claim keeps the dialog open with the failure and sends no follow-up GET'(t) {
		for (const mode of ['not-sent-rate-limited', 'rate-limited-409']) {
			await t.step(mode, async () => {
				const { server } = resetServer({ claim: mode });
				await open(t, server);
				await openDetails(t, 'claude:one');
				await t.until('usable', () => !!document.querySelector('.details [data-probe="reset-use"]'), null, { timeout: 10000 });
				await t.page.click('.details [data-probe="reset-use"]');
				await t.until('the dialog shows', () => !!document.querySelector('[data-probe="reset-dialog-use"]'), null, { timeout: 5000 });
				const getsBefore = resetRequests(server).filter((q) => q.method === 'GET' && q.path.endsWith('/claude%3Aone/reset-claims')).length;
				await t.check(`${mode}: one GET before claim`, getsBefore === 1, `GETs=${getsBefore}`);
				await t.page.click('[data-probe="reset-dialog-use"]');
				await t.until(`${mode}: the dialog stays open with the failure outcome`, () => (document.querySelector('[data-probe="reset-dialog-outcome"]')?.innerText || '').includes('Claude is limiting reset requests'), null, { timeout: 5000 });
				const dialog = await t.page.evaluate(() => ({
					title: document.querySelector('[data-probe="reset-dialog"] #rdialog-title')?.textContent?.trim() ?? '',
					outcome: document.querySelector('[data-probe="reset-dialog-outcome"]')?.textContent?.trim() ?? '',
					hasUse: !!document.querySelector('[data-probe="reset-dialog-use"]'),
					hasClose: !!document.querySelector('[data-probe="reset-dialog-close"]'),
				}));
				await t.check(`${mode}: dialog names Reset not used with Close and no Use button`, dialog.title === 'Reset not used' && dialog.hasClose && !dialog.hasUse, JSON.stringify(dialog));
				await t.page.waitForTimeout(400);
				const getsAfter = resetRequests(server).filter((q) => q.method === 'GET' && q.path.endsWith('/claude%3Aone/reset-claims')).length;
				await t.check(`${mode}: no follow-up inventory GET after rate-limited failure`, getsAfter === getsBefore, `before=${getsBefore} after=${getsAfter}`);
				await t.page.click('[data-probe="reset-dialog-close"]');
				await t.until(`${mode}: Close dismisses the dialog`, () => !document.querySelector('[data-probe="reset-dialog"]'), null, { timeout: 3000 });
				await t.check(`${mode}: Details keeps the failure line`, (await t.page.locator('.details [data-probe="reset-result"]').innerText()).includes('Claude is limiting reset requests'));
				if (mode === 'rate-limited-409') {
					await t.noConsoleErrors('only the injected 409 rate-limit reached the console', {
						allow: [/^Failed to load resource: the server responded with a status of 409 \(Conflict\) http:\/\/127\.0\.0\.1:\d+\/api\/accounts\/claude%3Aone\/reset-claims$/],
					});
					await t.app.provokedRequests([/\/api\/accounts\/claude%3Aone\/reset-claims$/], 'the injected 409 rate-limit');
				}
			});
		}
	},

	async 'resets: an expired confirmation says so; an unconfirmed claim blocks another until Check again'(t) {
		const { server, r } = resetServer({ claim: 'expired' });
		await open(t, server);
		await openDetails(t, 'claude:one');
		await t.until('usable', () => !!document.querySelector('.details [data-probe="reset-use"]'), null, { timeout: 10000 });
		await t.page.click('.details [data-probe="reset-use"]');
		await t.until('the dialog shows', () => !!document.querySelector('[data-probe="reset-dialog-use"]'), null, { timeout: 5000 });
		await t.page.click('[data-probe="reset-dialog-use"]');
		await t.until('the expiry is named in the dialog', () => (document.querySelector('[data-probe="reset-dialog-outcome"]')?.innerText || '').includes('this confirmation expired or was already used'), null, { timeout: 5000 });
		await t.page.click('[data-probe="reset-dialog-close"]');
		await t.until('the dialog closes', () => !document.querySelector('[data-probe="reset-dialog"]'), null, { timeout: 3000 });
		await t.until('the expiry is named', () => (document.querySelector('.details [data-probe="reset-result"]')?.innerText || '').includes('this confirmation expired or was already used'), null, { timeout: 5000 });
		await t.noConsoleErrors('only the injected reset conflict reached the console', {
			allow: [/^Failed to load resource: the server responded with a status of 409 \(Conflict\) http:\/\/127\.0\.0\.1:\d+\/api\/accounts\/claude%3Aone\/reset-claims$/],
		});
		r.claim = 'unconfirmed';
		await t.page.click('.details [data-probe="reset-use"]');
		await t.until('the dialog shows', () => !!document.querySelector('[data-probe="reset-dialog-use"]'), null, { timeout: 5000 });
		await t.page.click('[data-probe="reset-dialog-use"]');
		await t.until('the unconfirmed words show in the dialog', () => (document.querySelector('[data-probe="reset-dialog-outcome"]')?.innerText || '').includes('Reset was applied, but AAC could not confirm the new limits. Check again.'), null, { timeout: 5000 });
		await t.page.click('[data-probe="reset-dialog-close"]');
		await t.until('the unconfirmed dialog closes', () => !document.querySelector('[data-probe="reset-dialog"]'), null, { timeout: 3000 });
		await t.until('the unconfirmed words', () => (document.querySelector('.details [data-probe="reset-result"]')?.innerText || '').includes('Reset was applied, but AAC could not confirm the new limits. Check again.'), null, { timeout: 5000 });
		await t.check('every Use reset waits on it', await t.page.evaluate(() => [...document.querySelectorAll('.details [data-probe="reset-use"]')].every((b) => b.disabled)));
		await t.shot('resets-unconfirmed', 'the unconfirmed claim: the sentence and Check again under the table, every Use reset disabled');
		const before = claims(server).length;
		await t.page.click('.details [data-probe="resets-check"]');
		await t.until('Check again settles it', (words) => document.querySelector('.details [data-probe="reset-result"]')?.innerText.includes(words), PARTIAL, { timeout: 5000 });
		await t.check('Check again sent only a check, never a claim', claims(server).length === before
			&& resetRequests(server).some((q) => q.path.endsWith('/check') && q.body.attemptKey === KEY('9')));
		await t.app.provokedRequests([/\/api\/accounts\/claude%3Aone\/reset-claims$/], 'the blocked second claim (409)');
	},

	async 'resets: Open it again reads after the confirmation token expired'(t) {
		const { server } = resetServer({ confirmMs: 2_500 });
		await open(t, server);
		await openDetails(t, 'claude:one');
		await t.until('usable', () => !!document.querySelector('.details [data-probe="reset-use"]'), null, { timeout: 10000 });
		await t.page.click('.details [data-probe="reset-use"]');
		await t.until('the expired confirmation offers Open it again', () => !!document.querySelector('[data-probe="reset-dialog-reopen"]'), null, { timeout: 5000 });
		await t.check('Open it again is disabled while the token is outstanding', await t.page.evaluate(() => document.querySelector('[data-probe="reset-dialog-reopen"]')?.disabled === true));
		await t.until('Open it again enables after the token expiry', () => {
			const button = document.querySelector('[data-probe="reset-dialog-reopen"]');
			return !!button && !button.disabled;
		}, null, { timeout: 5000 });
		const before = resetRequests(server).length;
		await t.page.click('[data-probe="reset-dialog-reopen"]');
		for (let i = 0; i < 50 && resetRequests(server).length <= before; i++) await t.page.waitForTimeout(100);
		await t.check('Open it again started a reset read', resetRequests(server).length > before, String(resetRequests(server).length - before));
		const after = resetRequests(server).slice(before);
		await t.check('the recovery read hit inventory or prepare', after.some((q) => q.path.includes('/reset-claims')), JSON.stringify(after));
		await t.until('the dialog reopened', () => !!document.querySelector('[data-probe="reset-dialog"]'), null, { timeout: 5000 });
	},

	async 'resets: Details renders an exact large banked Codex count'(t) {
		for (const pose of [
			{ name: 'desktop', width: 1920, height: 1080 },
			{ name: 'phone', width: 402, height: 874, phone: true },
		]) {
			const { server } = resetServer({ largeCodex: true });
			await open(t, server, pose);
			await openDetails(t, BANKED_CODEX.id);
			await t.text('.details .dm-val', '25%');
			const group = t.page.locator('.details [data-probe="resets"]');
			await t.text('.details [data-probe="resets"] .fg-sum b', '5000000000 rate-limit resets left when last reported.');
			await group.scrollIntoViewIfNeeded();
			const rows = await tableRows(t);
			await t.check('the reading row reports the exact count', rows.length === 1
				&& rows[0].text.includes('5000000000 left') && !rows[0].button, JSON.stringify(rows));
			await t.shot(`banked-codex-${pose.name}`, `${pose.name}: the real banked reset count in Details`);
		}
	},

	async 'resets: remote Z.ai cards follow the reading: ready when live, last reported when cached, always linked to Z.ai; Qwen has no resets'(t) {
		const section = '.details [data-probe="resets"]';
		const seenZai = () => t.page.evaluate((sel) => ({
			reading: document.querySelector('.details [data-probe="details-reading"] .fg-cap .end')?.textContent.trim() ?? '',
			state: document.querySelector('.details .dt-sub')?.innerText ?? '',
			head: document.querySelector(`${sel} .fg-cap .end`)?.textContent.trim() ?? '',
			lead: document.querySelector(`${sel} .fg-sum b`)?.textContent.trim() ?? '',
			sum: document.querySelector(`${sel} .fg-sum`)?.textContent.trim() ?? '',
			text: document.querySelector(sel)?.innerText ?? '',
			words: [...document.querySelectorAll(`${sel} .resets-table tbody tr td.w`)].map((td) => td.firstChild?.textContent.trim() ?? ''),
			red: document.querySelectorAll(`${sel} .w-crit`).length,
		}), section);
		await t.step('live', async () => {
			const { server } = resetServer({ zaiAccount: (a) => ({ ...a, status: 'ok', message: null }) });
			await open(t, server);
			await openDetails(t, 'zai:z1');
			await t.page.waitForSelector(`${section} a[href^="https://z.ai/"]`);
			const seen = await seenZai();
			await t.check('live: the reading is live', /Live/.test(seen.state), seen.state);
			await t.equal('live: the cards are ready', seen.lead, '2 reset cards ready.');
			await t.equal('live: the head counts them ready', seen.head, '2 ready, 1 used');
			await t.equal('live: each row\'s state word', JSON.stringify(seen.words), JSON.stringify(['Ready', 'Used']));
			await t.visible(`${section} a[href^="https://z.ai/"]`, 'Use in Z.ai');
			const link = t.page.locator(`${section} a`, { hasText: 'Use in Z.ai' });
			await t.equal('Z.ai opens the coding-plan usage page', await link.getAttribute('href', { timeout: 10000 }),
				'https://z.ai/manage-apikey/coding-plan/personal/usage');
			await t.equal('Z.ai opens in a new tab', await link.getAttribute('target', { timeout: 10000 }), '_blank');
			const button = await link.evaluate((a) => {
				const style = getComputedStyle(a);
				return { primary: a.matches('.btn.sm.primary'), display: style.display, fill: style.backgroundColor,
					height: a.getBoundingClientRect().height };
			}, null, { timeout: 10000 });
			await t.check('Z.ai has the filled dashboard button style',
				button.primary && ['flex', 'inline-flex'].includes(button.display) &&
					button.fill !== 'rgba(0, 0, 0, 0)' && button.height >= 28, JSON.stringify(button));
			await t.check('live: no Use reset for Z.ai', await t.page.evaluate(() => !document.querySelector('.details [data-probe="reset-use"]')));
		});
		await t.step('cached', async () => {
			const sampledAt = at(-120);
			const { server } = resetServer({ zaiAccount: (a) => ({ ...a, sampledAt, fetchedAt: at(-1) }) });
			await open(t, server);
			await t.page.clock.setFixedTime(new Date());
			await openDetails(t, 'zai:z1');
			await t.page.waitForSelector(`${section} a[href^="https://z.ai/"]`);
			await t.until('cached: the inventory answered', () => /Check them in Z\.ai/.test(document.querySelector('.details [data-probe="resets"] .fg-sum')?.textContent ?? ''), null, { timeout: 10000 });
			const seen = await seenZai();
			await t.check('cached: the reading is cached', /Cached/.test(seen.state), seen.state);
			await t.check('cached: the reading carries its two-hour-old sample', seen.reading.endsWith(`, ${await sampleAge(t, sampledAt)}`), `${seen.reading}; the sample was taken ${sampledAt}`);
			await t.equal('cached: the head dates the cards by the reading', seen.head, `Last reported ${seen.reading}`);
			await t.equal('cached: the summary counts what was last reported', seen.lead, '2 reset cards left when last reported.');
			await t.check('cached: the summary still points to Z.ai', seen.sum.endsWith("Check them in Z.ai; AAC lists them but can't use them from here."), seen.sum);
			await t.check('cached: no head, summary or row calls a cached card ready', !/ready/i.test(seen.head) && !/ready/i.test(seen.lead) && !/\bReady\b/.test(seen.text), JSON.stringify(seen));
			await t.equal('cached: each row\'s state word', JSON.stringify(seen.words), JSON.stringify(['Last reported', 'Used']));
			await t.equal('cached: no red line for a provider that only lists its cards', seen.red, 0);
			await t.visible(`${section} a[href^="https://z.ai/"]`, 'Use in Z.ai');
			await t.check('cached: no Use reset for Z.ai', await t.page.evaluate(() => !document.querySelector('.details [data-probe="reset-use"]')));
			await t.shot('zai-remote-cached', 'Remote Z.ai cards from a cached reading: last reported with the reading time, linked to Z.ai. Synthetic data only.');
		});
		const { server } = resetServer();
		await open(t, server);
		await openDetails(t, 'zai:z1');
		await t.page.waitForSelector(`${section} a[href^="https://z.ai/"]`);
		await t.page.keyboard.press('Escape');
		await openDetails(t, 'qwen:q1');
		await t.text('.details [data-probe="resets"] .fg-sum b', 'No resets on this plan.');
		await t.check('Z.ai only checks inventory and Qwen sends no request',
			resetRequests(server).every((q) => q.method === 'GET' && q.path.includes('zai%3Az1')),
			JSON.stringify(resetRequests(server)));
	},

	async 'resets: dashboard Z.ai key shows exact packs with claims off'(t) {
		for (const pose of [{ width: 1440, height: 900 }, { width: 390, height: 844, phone: true }]) {
			const { server } = resetServer({ zaiLocal: true });
			await open(t, server, pose);
			await openDetails(t, 'zai:z1');
			const group = t.page.locator('.details [data-probe="resets"]');
			await group.locator('tbody tr').filter({ hasText: 'Weekly reset pack' }).waitFor();
			const text = await group.innerText();
			await t.check('weekly pack explains both token windows and the monthly limit',
				text.includes('Weekly reset pack') && text.includes('Starts a new 7-day week') &&
				text.includes('5-hour window') && text.includes('monthly limit'), text);
			await t.check('weekly claim is unproven and the 5-hour pack is read-only',
				text.includes('key can use a reset pack') && text.includes('5-hour reset pack') && text.includes('know what this refills'), text);
			await t.check('dashboard key has no send control or external claim link',
				await group.locator('[data-probe="reset-use"], a[href^="https://z.ai/"]').count() === 0);
			await t.check('only inventory read', resetRequests(server).length > 0 && resetRequests(server).every((q) => q.method === 'GET'),
				JSON.stringify(resetRequests(server)));
		}
	},

	async 'resets: an Antigravity claim without an answer holds every button, also after a reload, until Check again settles it'(t) {
		const server = antigravityServer();
		const lost = 'AAC sent the reset but got no clear answer, so it may have been used. Check again before using another.';
		const settled = 'This reset is no longer in the account. It was used, by this click or somewhere else.';
		const result = () => t.page.evaluate(() => document.querySelector('.details [data-probe="reset-result"]')?.innerText ?? '');
		const usable = () => t.page.evaluate(() => [...document.querySelectorAll('.details [data-probe="reset-use"]')].filter((b) => !b.disabled).length);
		await open(t, server);
		await openDetails(t, BANKED_ANTIGRAVITY.id);
		await t.until('usable', () => !!document.querySelector('.details [data-probe="reset-use"]'), null, { timeout: 10000 });
		const rows = await tableRows(t);
		await t.check('each row names the limits it refills', rows.length === 2 && rows[0].text.includes('Gemini weekly') && rows[1].text.includes('Claude and GPT 5-hour'), JSON.stringify(rows));
		await t.check('only the row Google allows has a button; the other gives the reason of Google', rows[0].button && !rows[1].button
			&& rows[1].text.includes('Google says your usage is still too low to use this reset.'), JSON.stringify(rows));
		await t.page.click('.details [data-probe="reset-use"]');
		await t.until('the dialog shows', () => !!document.querySelector('[data-probe="reset-dialog-use"]'), null, { timeout: 5000 });
		await t.text('[data-probe="reset-dialog-refills"]', 'Gemini weekly');
		await t.check('nothing about OpenAI in the dialog', await t.page.evaluate(() => !/OpenAI/.test(document.querySelector('[data-probe="reset-dialog"]').innerText)));
		await t.shot('resets-antigravity-dialog', 'the confirmation for one Antigravity reset: account, reset, the limit it refills, expiry and cost');
		await t.page.click('[data-probe="reset-dialog-use"]');
		await t.until('the lost answer is said in the dialog', (words) => (document.querySelector('[data-probe="reset-dialog-outcome"]')?.innerText || '').includes(words), lost, { timeout: 5000 });
		await t.page.click('[data-probe="reset-dialog-close"]');
		await t.check('no usable button beside the open claim', (await usable()) === 0, await result());
		await t.page.reload();
		await t.until('Accounts drawn again', () => document.querySelectorAll('.prov[data-provider]').length >= 9, null, { timeout: 45000, hard: true });
		await openDetails(t, BANKED_ANTIGRAVITY.id);
		await t.until('Check again is offered after the reload', () => !!document.querySelector('.details [data-probe="resets-check"]'), null, { timeout: 10000 });
		await t.check('still no usable button after the reload', (await usable()) === 0, await result());
		await t.shot('resets-antigravity-unconfirmed', 'the unconfirmed Antigravity claim after a reload: the sentence, Check again, no usable button');
		await t.page.click('.details [data-probe="resets-check"]');
		await t.until('Check again closes the claim', (words) => (document.querySelector('.details [data-probe="reset-result"]')?.innerText || '').includes(words), settled, { timeout: 5000 });
		await t.check('one claim in all, naming its entry and confirmation', claims(server).length === 1 && claims(server)[0].body.grantKey === KEY('a') && claims(server)[0].body.confirmationToken === KEY('1'), JSON.stringify(claims(server)));
	},

	async 'resets: on a 390 phone and the folded Duo the sheet keeps every button reachable and unclipped'(t) {
		for (const pose of [{ name: 'phone-390', width: 390, height: 844, phone: true, safe: '0,0,34,0' }, { name: 'duo-folded', width: 466, height: 678, phone: true, duo: true, safe: '0,84,34,0' }]) {
			await t.step(pose.name, async () => {
				const { server } = resetServer();
				await open(t, server, pose);
				await openDetails(t, 'claude:one');
				await t.until('usable', () => !!document.querySelector('.details [data-probe="reset-use"]'), null, { timeout: 10000 });
				await t.page.evaluate(() => document.querySelector('.details [data-probe="resets"]').scrollIntoView({ block: 'start' }));
				await t.page.waitForTimeout(300);
				const fit = await t.page.evaluate(() => {
					const st = getComputedStyle(document.documentElement);
					const right = innerWidth - (parseFloat(st.getPropertyValue('--safe-right')) || 0);
					const table = document.querySelector('.details .resets-table');
					const buttons = [...document.querySelectorAll('.details [data-probe="reset-use"]')].map((b) => b.getBoundingClientRect());
					const clipped = [...document.querySelectorAll('.details .fg *')].filter((el) => el.scrollWidth > el.clientWidth + 1 && getComputedStyle(el).overflowX === 'hidden').length;
					return { wide: table.scrollWidth > table.parentElement.clientWidth + 1, buttons: buttons.map((r) => [Math.round(r.left), Math.round(r.right), Math.round(r.height)]), inside: buttons.every((r) => r.left >= 0 && r.right <= right + 0.5 && r.height >= 24), clipped, right };
				});
				await t.check(`${pose.name}: the table fits the sheet`, !fit.wide, JSON.stringify(fit));
				await t.check(`${pose.name}: every Use reset is inside the screen and at least 24 px tall`, fit.inside, JSON.stringify(fit));
				await t.check(`${pose.name}: no clipped text in the fact groups`, fit.clipped === 0, JSON.stringify(fit));
				await t.shot(`resets-${pose.name}`, `${pose.name}: Details sheet at the Resets and balances group: State / Refills / Expires, Use reset under each usable expiry, nothing cut off`);
				await t.page.click('.details [data-probe="reset-use"]');
				await t.until('the dialog shows', () => !!document.querySelector('[data-probe="reset-dialog-use"]'), null, { timeout: 5000 });
				const dialog = await t.page.evaluate(() => [...document.querySelectorAll('.reset-dialog .a-btns .btn')].map((b) => { const r = b.getBoundingClientRect(); return r.left >= 0 && r.right <= innerWidth && r.bottom <= innerHeight && r.height >= 24; }));
				await t.check(`${pose.name}: Cancel and Use this reset are on screen`, dialog.length === 2 && dialog.every(Boolean), JSON.stringify(dialog));
				await t.shot(`resets-dialog-${pose.name}`, `${pose.name}: the confirm dialog with full-width Cancel and Use this reset`);
				await t.page.click('[data-probe="reset-dialog-cancel"]');
				await t.check(`${pose.name}: nothing was claimed`, claims(server).length === 0);
			});
		}
	},

	async 'resets: on a 390 phone and the folded Duo the Resets time-left line stays whole on one line'(t) {
		for (const pose of [{ name: 'phone-390', width: 390, height: 844, phone: true, safe: '0,0,34,0' }, { name: 'duo-folded', width: 466, height: 678, phone: true, duo: true, safe: '0,84,34,0' }]) {
			await t.step(pose.name, async () => {
				const { server } = resetServer({
					readRefusal: 'stale-inventory',
					claudeAccount: (a) => ({
						...a, status: 'ok', message: null, sampledAt: at(-1), fetchedAt: at(-1),
						windows: [
							...a.windows.filter((w) => !w.key.startsWith('reset_credit')),
							grantWindow(1, 'available', 1, 29, ['five_hour', 'seven_day', 'seven_day_overage_included']),
							{ ...grantWindow(2, 'saved', 2, 34, ['seven_day', 'seven_day_overage_included']), limit: 2, used: 0 },
							grantWindow(3, 'used', 0, 118, ['seven_day_overage_included']),
						].map((w) => w.key.startsWith('reset_credit') ? { ...w, status: 'cached', sampledAt: at(-120) } : w),
					}),
				});
				await open(t, server, pose);
				await openDetails(t, 'claude:one');
				await t.until('the saved row says 2 left', () => [...document.querySelectorAll('.details .resets-table td.w small')].some((s) => s.textContent.trim() === '2 left'), null, { timeout: 10000 });
				await t.page.evaluate(() => document.querySelector('.details [data-probe="resets"]').scrollIntoView({ block: 'start' }));
				const seen = await t.page.evaluate(() => {
					const lines = (node) => {
						const range = document.createRange();
						range.selectNodeContents(node);
						return new Set([...range.getClientRects()].filter((r) => r.width > 0).map((r) => Math.round(r.top))).size;
					};
					return [...document.querySelectorAll('.details .resets-table tbody td.w')].map((td) => {
						const small = td.querySelector('small');
						return {
							word: td.firstChild?.textContent.trim() ?? '', wordLines: td.firstChild ? lines(td.firstChild) : 0,
							left: small?.textContent.trim() ?? null, leftLines: small ? lines(small) : 0,
							leftWraps: small ? getComputedStyle(small).whiteSpace !== 'nowrap' : false,
						};
					});
				});
				const facts = JSON.stringify(seen);
				await t.check(`${pose.name}: every state word sits on one line`, seen.length > 0 && seen.every((c) => c.wordLines === 1), facts);
				await t.check(`${pose.name}: each time-left line is one line, never an orphaned word`, seen.filter((c) => c.left).every((c) => c.leftLines === 1 && !c.leftWraps), facts);
				await t.crop(`resets-time-left-${pose.name}`, '.details .resets-table', `${pose.name}: Resets rows with 2 left on one line`);
			});
		}
	},

	async 'resets: Check again busy state stays with its account across navigation'(t) {
		let release;
		const checkGate = new Promise((resolve) => { release = resolve; });
		const { server } = resetServer({ claim: 'unconfirmed', two: true, checkGate });
		await open(t, server);
		await openDetails(t, 'claude:one');
		await t.until('usable', () => !!document.querySelector('.details [data-probe="reset-use"]'), null, { timeout: 10000 });
		await t.page.click('.details [data-probe="reset-use"]');
		await t.until('the dialog shows', () => !!document.querySelector('[data-probe="reset-dialog-use"]'), null, { timeout: 5000 });
		await t.page.click('[data-probe="reset-dialog-use"]');
		await t.until('the unconfirmed dialog shows', () => !!document.querySelector('[data-probe="reset-dialog-close"]'), null, { timeout: 5000 });
		await t.page.click('[data-probe="reset-dialog-close"]');
		await t.until('the unconfirmed words', () => (document.querySelector('.details [data-probe="reset-result"]')?.innerText || '').includes('Reset was applied, but AAC could not confirm the new limits. Check again.'), null, { timeout: 5000 });
		await t.page.click('.details [data-probe="resets-check"]');
		await t.until('A shows Checking while its read is held', () => document.querySelector('.details [data-probe="resets-check"]')?.textContent === 'Checking\u2026', null, { timeout: 5000 });
		await t.check('A\'s own Check again is disabled while its read is held', await t.page.evaluate(() => document.querySelector('.details [data-probe="resets-check"]').disabled));
		await t.page.keyboard.press('Escape');
		await openDetails(t, 'claude:two');
		await t.until('B offers its own Check again', () => !!document.querySelector('.details [data-probe="resets-check"]'), null, { timeout: 10000 });
		const b = t.page.locator('.details [data-probe="resets-check"]');
		await t.check('B\'s Check again is enabled while A\'s read is held', !(await b.isDisabled()), String(await b.isDisabled()));
		await t.check('B\'s button does not say Checking', (await b.textContent()) === 'Check again', await b.textContent());
		release();
		await t.page.keyboard.press('Escape');
		await openDetails(t, 'claude:one');
		await t.until('A shows the confirmed answer', (words) => (document.querySelector('.details [data-probe="reset-result"]')?.innerText || '').includes(words), PARTIAL, { timeout: 5000 });
		const a = t.page.locator('.details [data-probe="resets-check"]');
		await t.check('A shows the answer with no stuck Checking button', (await a.count()) === 0 || !(await a.isDisabled()), `count=${await a.count()}`);
		await t.page.keyboard.press('Escape');
		await openDetails(t, 'claude:two');
		await t.until('B still offers Check again', () => !!document.querySelector('.details [data-probe="resets-check"]'), null, { timeout: 10000 });
		await t.check('B\'s Check again is still enabled after A settled', !(await b.isDisabled()), String(await b.isDisabled()));
		await t.check('Check again sent one check and never another claim', claims(server).length === 1
			&& resetRequests(server).filter((q) => q.path.endsWith('/check')).length === 1, JSON.stringify(resetRequests(server)));
		await t.shot('resets-check-busy-scope', 'B\'s Check again enabled while A\'s check was in flight and after it settled');
	},

	async 'resets: a check on another account cannot re-open a live check'(t) {
		let release;
		const checkGate = new Promise((resolve) => { release = resolve; });
		const { server } = resetServer({ claim: 'unconfirmed', two: true, checkGate });
		await open(t, server);
		await openDetails(t, 'claude:one');
		await t.until('usable', () => !!document.querySelector('.details [data-probe="reset-use"]'), null, { timeout: 10000 });
		await t.page.click('.details [data-probe="reset-use"]');
		await t.until('the dialog shows', () => !!document.querySelector('[data-probe="reset-dialog-use"]'), null, { timeout: 5000 });
		await t.page.click('[data-probe="reset-dialog-use"]');
		await t.until('the unconfirmed dialog shows', () => !!document.querySelector('[data-probe="reset-dialog-close"]'), null, { timeout: 5000 });
		await t.page.click('[data-probe="reset-dialog-close"]');
		await t.until('the unconfirmed words', () => (document.querySelector('.details [data-probe="reset-result"]')?.innerText || '').includes('Check again.'), null, { timeout: 5000 });
		await t.page.click('.details [data-probe="resets-check"]');
		await t.until('A shows Checking while its read is held', () => document.querySelector('.details [data-probe="resets-check"]')?.textContent === 'Checking\u2026', null, { timeout: 5000 });
		await t.page.keyboard.press('Escape');
		await openDetails(t, 'claude:two');
		await t.until('B offers its own Check again', () => !!document.querySelector('.details [data-probe="resets-check"]'), null, { timeout: 10000 });
		await t.page.click('.details [data-probe="resets-check"]');
		await t.until('B settled', () => document.querySelector('.details [data-probe="resets-check"]')?.textContent === 'Check again', null, { timeout: 5000 });
		await t.page.keyboard.press('Escape');
		await openDetails(t, 'claude:one');
		await t.until('A still offers its button', () => !!document.querySelector('.details [data-probe="resets-check"]'), null, { timeout: 10000 });
		const a = t.page.locator('.details [data-probe="resets-check"]');
		const aDisabled = await a.isDisabled();
		const aText = await a.textContent();
		if (!aDisabled) await a.click();
		await new Promise((r) => setTimeout(r, 500));
		const oneChecks = resetRequests(server).filter((q) => q.path === '/api/accounts/claude%3Aone/reset-claims/check').length;
		release();
		await t.check('A stays busy while its first read is held', aDisabled, `disabled=${aDisabled} text=${aText}`);
		await t.check('A never has two check reads in flight', oneChecks === 1, `claude:one checks in flight=${oneChecks}; ${JSON.stringify(resetRequests(server).map((q) => q.path))}`);
		await t.noConsoleErrors('console: only the fixture\'s aborted check for B', { allow: [/net::ERR_FAILED/] });
		await t.app.provokedRequests([/\/api\/accounts\/claude%3Atwo\/reset-claims\/check$/], 'the check the test aborts');
	},

	async 'resets: an answer landing while another account is shown still ends its own busy state'(t) {
		let release;
		const checkGate = new Promise((resolve) => { release = resolve; });
		const { server } = resetServer({ claim: 'unconfirmed', two: true, checkGate });
		const fail = (status, payload) => ({ status, contentType: 'application/json', body: JSON.stringify(payload) });
		server.routes.unshift(['POST', /^\/api\/accounts\/claude%3Aone\/reset-claims\/check$/, async () => { await checkGate; return fail(503, { error: 'busy' }); }]);
		await open(t, server);
		await openDetails(t, 'claude:one');
		await t.until('usable', () => !!document.querySelector('.details [data-probe="reset-use"]'), null, { timeout: 10000 });
		await t.page.click('.details [data-probe="reset-use"]');
		await t.until('the dialog shows', () => !!document.querySelector('[data-probe="reset-dialog-use"]'), null, { timeout: 5000 });
		await t.page.click('[data-probe="reset-dialog-use"]');
		await t.until('the unconfirmed dialog shows', () => !!document.querySelector('[data-probe="reset-dialog-close"]'), null, { timeout: 5000 });
		await t.page.click('[data-probe="reset-dialog-close"]');
		await t.until('the unconfirmed words', () => (document.querySelector('.details [data-probe="reset-result"]')?.innerText || '').includes('Check again.'), null, { timeout: 5000 });
		await t.page.click('.details [data-probe="resets-check"]');
		await t.until('A shows Checking while its read is held', () => document.querySelector('.details [data-probe="resets-check"]')?.textContent === 'Checking\u2026', null, { timeout: 5000 });
		await t.page.keyboard.press('Escape');
		await openDetails(t, 'claude:two');
		await t.until('B offers its own Check again', () => !!document.querySelector('.details [data-probe="resets-check"]'), null, { timeout: 10000 });
		release();
		await new Promise((r) => setTimeout(r, 2000));
		await t.page.keyboard.press('Escape');
		await openDetails(t, 'claude:one');
		await new Promise((r) => setTimeout(r, 1000));
		const a = t.page.locator('.details [data-probe="resets-check"]');
		const n = await a.count();
		const stuck = n > 0 && (await a.isDisabled());
		await t.check('A is not stuck Checking after its answer landed on B', !stuck, `count=${n} text=${n ? await a.textContent() : ''}`);
		await t.noConsoleErrors('console: only the fixture\'s refused 503', { allow: [/status of 503/] });
		await t.shot('resets-check-retired-offpage', 'A\'s Check again after its refused read landed while B was shown');
		await t.app.provokedRequests([/\/api\/accounts\/claude%3Aone\/reset-claims\/check$/], 'the stubbed unavailable check (503)');
	},

	async 'resets: the inventory note Check again with no claim attempt reads once and says Checking while it reads'(t) {
		const readHold = { gate: null };
		const { server } = resetServer({ readRefusal: 'reset-inventory-unavailable', readHold });
		await open(t, server);
		await openDetails(t, 'claude:one');
		const button = '.details [data-probe="resets-check"]';
		await t.until('the unread inventory note offers Check again', (sel) => document.querySelector(sel)?.textContent === 'Check again', button, { timeout: 10000, hard: true });
		const reads = () => resetRequests(server).filter((q) => q.method === 'GET' && q.path.endsWith('/claude%3Aone/reset-claims')).length;
		const checks = () => resetRequests(server).filter((q) => q.path.endsWith('/check')).length;
		let release;
		readHold.gate = new Promise((resolve) => { release = resolve; });
		const before = reads();
		await t.page.click(button);
		await t.until('the button says Checking while the read is held', (sel) => document.querySelector(sel)?.textContent === 'Checking\u2026', button, { timeout: 5000 });
		await t.check('Check again is disabled while the read is held', await t.page.evaluate((sel) => document.querySelector(sel)?.disabled === true, button));
		await t.page.evaluate((sel) => { for (let i = 0; i < 3; i++) document.querySelector(sel)?.click(); }, button);
		await t.page.waitForTimeout(800);
		await t.check('repeated taps while the read is held start one inventory read', reads() - before === 1, `reads started: ${reads() - before}`);
		readHold.gate = null;
		release();
		await t.until('the button offers Check again after the read', (sel) => document.querySelector(sel)?.textContent === 'Check again', button, { timeout: 10000 });
		await t.check('Check again is enabled after the read', await t.page.evaluate((sel) => document.querySelector(sel)?.disabled === false, button));
		await t.check('no claim check was sent without an attempt', checks() === 0 && claims(server).length === 0, JSON.stringify(resetRequests(server)));
	},

	async 'resets: an already-used claim keeps the dialog open with Reset already used'(t) {
		const { server } = resetServer({ claim: 'already-used' });
		await open(t, server);
		await openDetails(t, 'claude:one');
		await t.until('usable', () => !!document.querySelector('.details [data-probe="reset-use"]'), null, { timeout: 10000 });
		await t.page.click('.details [data-probe="reset-use"]');
		await t.until('the dialog shows', () => !!document.querySelector('[data-probe="reset-dialog-use"]'), null, { timeout: 5000 });
		await t.page.click('[data-probe="reset-dialog-use"]');
		await t.until('the dialog stays open with the already-used outcome',
			() => (document.querySelector('[data-probe="reset-dialog-outcome"]')?.innerText || '').includes('That reset was already used.'),
			null, { timeout: 5000 });
		const dialog = await t.page.evaluate(() => ({
			title: document.querySelector('[data-probe="reset-dialog"] #rdialog-title')?.textContent?.trim() ?? '',
			outcome: document.querySelector('[data-probe="reset-dialog-outcome"]')?.textContent?.trim() ?? '',
			hasUse: !!document.querySelector('[data-probe="reset-dialog-use"]'),
			hasClose: !!document.querySelector('[data-probe="reset-dialog-close"]'),
		}));
		await t.check('already-used dialog shows Reset already used with Close and no Use button',
			dialog.title === 'Reset already used' && dialog.hasClose && !dialog.hasUse, JSON.stringify(dialog));
		await t.page.click('[data-probe="reset-dialog-close"]');
		await t.until('Close dismisses the dialog', () => !document.querySelector('[data-probe="reset-dialog"]'), null, { timeout: 3000 });
		await t.check('Details keeps the already-used line',
			(await t.page.locator('.details [data-probe="reset-result"]').innerText()).includes('That reset was already used.'));
	},

	async 'resets: returning focus or visibility to a fresh Details tab adds no live inventory read'(t) {
		const { server, stats } = resetServer();
		await open(t, server);
		await openDetails(t, 'claude:one');
		await t.until('usable', () => !!document.querySelector('.details [data-probe="reset-use"]'), null, { timeout: 10000 });
		const liveBefore = stats.liveGets;
		await t.equal('opening Details made one live inventory GET', liveBefore, 1);
		await t.page.evaluate(() => {
			document.dispatchEvent(new Event('visibilitychange'));
			window.dispatchEvent(new Event('focus'));
			window.dispatchEvent(new Event('aac-shown'));
		});
		await t.page.waitForTimeout(2_200);
		await t.page.evaluate(() => {
			window.dispatchEvent(new Event('focus'));
			document.dispatchEvent(new Event('visibilitychange'));
		});
		await t.page.waitForTimeout(400);
		await t.equal('focus and visibility events on fresh Details add zero live GETs', stats.liveGets, liveBefore);
		await t.page.click('.details [data-probe="reset-use"]');
		await t.until('the dialog shows', () => !!document.querySelector('[data-probe="reset-dialog-use"]'), null, { timeout: 5000 });
		await t.equal('pressing Use after focus bursts still made one live GET total', stats.liveGets, 1);
		await t.page.click('[data-probe="reset-dialog-use"]');
		await t.until('the dialog closes on confirmed claim', () => !document.querySelector('[data-probe="reset-dialog"]'), null, { timeout: 5000 });
		await t.equal('one claim was sent', claims(server).length, 1);
	},

	async 'resets: a second tab on the same Details syncs hints from ledger only and adds no live read before claim'(t) {
		let releaseClaim;
		const claimGate = new Promise((resolve) => { releaseClaim = resolve; });
		const pages = [];
		let hintSeq = 0;
		const broadcastHint = (stage) => {
			const payload = JSON.stringify({ type: 'reset-claims-changed', id: `srv-${stage}-${++hintSeq}` });
			setTimeout(() => {
				for (const page of pages) {
					if (!page.isClosed()) {
						page.evaluate((msg) => window.__hints?.send(msg), payload).catch(() => {});
					}
				}
			}, 10);
		};
		const { server, stats } = resetServer({ claimGate, onHint: broadcastHint });
		await t.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1, serviceWorkers: 'block' });
		await t.page.addInitScript(fakeHintSocket);
		await t.app.signIn();
		await serveResetsOn(t, t.page, server, 'A');
		pages.push(t.page);
		await t.goto('/app/accounts?e2e', { settleMs: 300 });
		await t.until('Page A accounts drawn', () => document.querySelectorAll('.prov[data-provider]').length >= 9, null, { timeout: 45000, hard: true });
		await openDetails(t, 'claude:one');
		await t.until('Page A usable', () => !!document.querySelector('.details [data-probe="reset-use"]'), null, { timeout: 10000 });
		await t.until('Page A opened hint socket', () => window.__hints.sockets.length > 0, null, { timeout: 10000 });

		const pageB = await t.context.newPage();
		try {
			await pageB.addInitScript(fakeHintSocket);
			await serveResetsOn(t, pageB, server, 'B');
			pages.push(pageB);
			await pageB.goto(new URL('/app/accounts?e2e', t.page.url()).href, { waitUntil: 'domcontentloaded' });
			await pageB.waitForFunction(() => document.querySelectorAll('.prov[data-provider]').length >= 9, null, { timeout: 45000 });
			await pageB.click('.acc-item[data-row="claude:one"] .acc-email');
			await pageB.waitForFunction(() => !!document.querySelector('.details [data-probe="reset-use"]'), null, { timeout: 10000 });
			await pageB.waitForFunction(() => window.__hints.sockets.length > 0, null, { timeout: 10000 });
			await t.page.evaluate(() => window.__hints.open());
			await pageB.evaluate(() => window.__hints.open());
			await t.page.waitForTimeout(400);

			const liveBeforePress = stats.liveGets;
			const hintCountBefore = stats.hintGets;
			await t.page.click('.details [data-probe="reset-use"]');
			await t.until('Page A dialog shows', () => !!document.querySelector('[data-probe="reset-dialog-use"]'), null, { timeout: 5000 });
			await pageB.waitForFunction(
				() => {
					const buttons = [...document.querySelectorAll('.details [data-probe="reset-use"]')];
					return buttons.length > 0 && buttons.every((b) => b.disabled);
				},
				null,
				{ timeout: 10000 },
			);
			await t.page.waitForTimeout(300);
			await t.equal('Page B hint sync after prepare added zero live GETs', stats.liveGets, liveBeforePress);
			await t.check('Page B synced prepare via ledger-only hint GET', stats.hintGets > hintCountBefore, `hintGets=${stats.hintGets}`);

			await t.page.click('[data-probe="reset-dialog-use"]');
			await pageB.waitForFunction(
				() => (document.querySelector('.details [data-probe="reset-result"]')?.innerText || '').includes('still unconfirmed'),
				null,
				{ timeout: 10000 },
			);
			await t.page.waitForTimeout(300);
			await t.equal('in-flight claim hint added zero live GETs on either tab', stats.liveGets, liveBeforePress);

			releaseClaim();
			await t.until('Page A dialog closes on confirmed claim', () => !document.querySelector('[data-probe="reset-dialog"]'), null, { timeout: 5000 });
			await t.until('Page A shows confirmed result', (words) => document.querySelector('.details [data-probe="reset-result"]')?.innerText.includes(words), PARTIAL, { timeout: 5000 });
			await pageB.waitForFunction(() => !!document.querySelector('.details [data-probe="reset-history"]'), null, { timeout: 10000 });
			const pageBLiveAfterOpen = resetRequests(server).filter(
				(q) => q.tab === 'B' && q.method === 'GET' && !q.hintOnly,
			).length;
			await t.equal('Page B made only its initial open GET and zero live hint GETs', pageBLiveAfterOpen, 1);
			const pageALiveBeforeClaim = resetRequests(server)
				.slice(0, resetRequests(server).findIndex((q) => q.method === 'POST' && /\/reset-claims$/.test(q.path)))
				.filter((q) => q.tab === 'A' && q.method === 'GET' && !q.hintOnly)
				.length;
			await t.equal('Page A made exactly one live GET before claim POST', pageALiveBeforeClaim, 1);
			await t.equal('exactly one claim was sent', claims(server).length, 1);
		} finally {
			releaseClaim();
			await pageB.close();
		}
	},
};
