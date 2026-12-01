// A fake server for the account routes, answered inside the page (Playwright routes reach the dashboard's iframe
// too): made-up accounts, keys, codes and app results only. Used by checks/accounts-frame.check.mjs (flows) and
// accounts-images/ (whole-page images). Every request that reaches it is recorded, so a check can say exactly what
// the page sent.

const NOW = Date.now();
export const at = (minutes) => new Date(NOW + minutes * 60_000).toISOString();
const quota = (key, label, used, minutes, reset) => ({ key, label, usedPercent: used, remainingPercent: 100 - used, resetAt: at(reset), windowMinutes: minutes });
const account = (id, provider, email, plan, windows, extra = {}) => ({
	id, provider, providerLabel: provider, label: email, email, plan, platform: 'ubuntu', host: 'ubuntu', source: 'fixture', status: 'ok', message: null,
	fetchedAt: at(-2), sampledAt: at(-2), isActive: false, hidden: false, trayHidden: false, windows, capabilities: {}, signInNeeded: [], ...extra,
});
const caps = (more = {}) => ({ add: true, signInAgain: true, replaceKey: true, remove: true, recheck: true, multiAccount: true, ...more });
const provider = (id, accountCount, more = {}) => ({ id, accountCount, signIn: { available: true }, capabilities: caps(more) });

/** The dashboard response: every provider, long made-up names, one hidden account. `rich` adds the other providers' accounts. */
export function dashboard({ rich = false, loginsStep3 = false } = {}) {
	const accounts = [
		account('claude:one', 'claude', 'one.claude@example.invalid', 'max', [quota('five_hour', 'Five-hour usage', 30, 300, 120), quota('seven_day', 'Weekly usage', 20, 10080, 3000)], { capabilities: { claudeProfileId: 'one', claudePlatforms: ['mac', 'windows'] } }),
		account('codex:one', 'codex', 'codex.active@example.invalid', 'pro', [quota('five_hour', '5h', 55, 300, 130), quota('seven_day', 'week', 44, 10080, 2300)], { isActive: true, capabilities: { codexProfile: 'one' } }),
		account('codex:two', 'codex', 'codex.second@example.invalid', 'plus', [quota('five_hour', '5h', 12, 300, 250), quota('seven_day', 'week', 31, 10080, 7000)], { capabilities: { codexProfile: 'two' } }),
		account('kimi-code:k1', 'kimi-code', 'kimi.key@example.invalid', 'pro', [quota('weekly', 'Weekly usage', 63, 10080, 4000)]),
	];
	if (rich) {
		accounts.splice(1, 0,
			account('claude:two', 'claude', 'a.very.long.example.name@example.invalid', 'pro', [quota('five_hour', 'Five-hour usage', 9, 300, 160), quota('seven_day', 'Weekly usage', 93, 10080, 3500)], { capabilities: { claudeProfileId: 'two', claudePlatforms: ['mac'] } }),
			account('claude:three', 'claude', 'third-claude-with-a-long-name@example.invalid', 'max', [quota('five_hour', 'Five-hour usage', 94, 300, 60)], { capabilities: { claudeProfileId: 'three', claudePlatforms: ['mac', 'windows'] }, sampledAt: at(-45), fetchedAt: at(-45) }));
		accounts.push(
			account('antigravity:a1', 'antigravity', 'agy.workspace@example.invalid', 'pro', [quota('gemini-pro', 'Gemini Pro', 22, 300, 200)], { capabilities: { antigravityProfileId: 'a1' }, isActive: true }),
			account('cursor:c1', 'cursor', 'cursor.team.seat@example.invalid', 'pro', [quota('monthly', 'Monthly usage', 18, 43200, 20000)]),
			account('cursor:c2', 'cursor', 'cursor.second.seat@example.invalid', 'pro', [quota('monthly', 'Monthly usage', 71, 43200, 26000)]),
			account('muse:m1', 'muse', 'muse.code@example.invalid', 'pro', [quota('weekly', 'Weekly usage', 12, 10080, 9000)]),
			account('qwen:q1', 'qwen', 'qwen.token.plan@example.invalid', 'pro', [quota('monthly', 'Monthly usage', 41, 43200, 15000)]),
			account('zai:z1', 'zai', 'zai.coding.plan@example.invalid', 'pro', [quota('five_hour', 'Five-hour usage', 27, 300, 120)]),
			account('opencode-go:o1', 'opencode-go', 'opencode.go@example.invalid', 'go', [quota('monthly', 'Monthly usage', 5, 43200, 30000)]),
		);
	}
	const count = (id) => accounts.filter((a) => a.provider === id).length;
	return {
		schemaVersion: 1,
		updatedAt: at(-1),
		loginsStep3,
		accounts,
		providers: ['claude', 'codex', 'antigravity', 'cursor', 'muse', 'kimi-code', 'qwen', 'zai', 'opencode-go', 'mistral'].map((id) => provider(id, count(id))),
		settings: { refreshIntervalSeconds: 60, hiddenProviders: [], hiddenAccountIds: rich ? ['cursor:c2'] : [], trayHiddenProviders: [], trayHiddenAccountIds: [] },
	};
}

const APPS = [['claude-code', 'Claude Code'], ['claude-desktop', 'Claude Desktop'], ['codex-cli', 'Codex CLI'], ['codex-desktop', 'Codex Desktop'], ['antigravity-cli', 'Antigravity CLI'], ['muse-code', 'Muse Code'], ['omp', 'OMP'], ['zcode', 'ZCode'], ['t3-code', 'T3 Code'], ['t3-acp-adapters', 'T3 ACP adapters']];
// Real results with long words (deep review 2026-11-26): the committed agent contract rows
// (tests/spec/agent/app-update-rows.json: the Windows MSIX version, the T3 nightly, the timed-out computer) and the two
// Muse model-refresh failures (tests/accounts-view.test.mjs), keyed by computer and app.
const CATALOG = 'The new models are not registered yet. Open Muse once on this computer, then run Update apps again.';
const CONTRACT = {
	'windows|codex-desktop': { status: 'updated', previousVersion: '26.1101.9.0', version: '26.1113.36452.0', message: 'Updated: it closed, installed the update and reopened.' },
	'nas1|t3-code': { status: 'updated', previousVersion: '', version: '0.1.10-nightly.20261113.4616', message: 'Updated; the T3 server restart is scheduled about 30 seconds after this update job finishes.' },
	'nas1|omp': { status: 'unknown', previousVersion: '', version: '', message: 'Timed out: this computer did not finish in time.' },
	'ubuntu|muse-code': { status: 'restart_failed', previousVersion: '1.2.3', version: '1.2.4', message: CATALOG },
	'mac|muse-code': { status: 'failed', previousVersion: '1.2.3', version: '1.2.3', message: CATALOG },
};

/** A finished Update apps run on four computers: mostly current, a few updated, one failed, one needing action.
 * `restartFailed` adds a Windows Codex Desktop that updated but did not reopen (a second failure); with `contract`
 * (the real long results in CONTRACT, Windows Codex Desktop among them) that failure is Windows Claude Desktop's. */
export function updateJob({ restartFailed = false, contract = false } = {}) {
	const results = [];
	for (const host of ['mac', 'windows', 'ubuntu', 'nas1']) {
		for (const [appId, appLabel] of APPS) {
			if (host === 'nas1' && appId.includes('desktop')) continue;
			let status = 'current', version = '1.4.2', previousVersion = '', message = '';
			if (appId === 'claude-code' && host !== 'windows') { status = 'updated'; previousVersion = '2.1.0'; version = '2.1.3'; }
			if (appId === 'codex-desktop' && host === 'mac') { status = 'action_required'; message = 'Quit Codex Desktop to finish the update.'; }
			if (appId === 'zcode' && host === 'windows') { status = 'not_installed'; version = ''; }
			if (restartFailed && appId === (contract ? 'claude-desktop' : 'codex-desktop') && host === 'windows') { status = 'restart_failed'; previousVersion = '1.4.1'; message = `Updated, but ${appLabel} did not open again.`; }
			if (contract && CONTRACT[`${host}|${appId}`]) ({ status, previousVersion, version, message } = CONTRACT[`${host}|${appId}`]);
			let diagnostics;
			if (appId === 'antigravity-cli' && host === 'nas1') {
				status = 'failed'; message = 'The download stopped: connection reset.';
				// Include old saved fields to check that the page hides them.
				diagnostics = { cause: 'installer_failed', tool: 'agy', command: 'agy update', exitCode: 1, phases: { checking: 900, updating: 4200 }, tail: 'Error: connection reset by peer' };
			}
			results.push({ platform: host, appId, appLabel, status, version, previousVersion, message, ...(diagnostics ? { diagnostics } : {}) });
		}
	}
	return { id: '0123abcd-0000-4000-8000-00000000abcd', state: 'succeeded', startedAt: at(-190), finishedAt: at(-182), expectedResults: results.length, results };
}

/** A running Update apps job (the POST /api/app-updates/start answer): no results yet, one computer working. */
export function runJob() {
	return {
		id: '0123abcd-2222-4000-8000-00000000abcd',
		state: 'running',
		startedAt: at(0),
		finishedAt: null,
		activePlatform: 'mac',
		cancelRequested: false,
		expectedResults: 38,
		hosts: {
			mac: { state: 'running', currentApp: 'claude-code', phase: 'updating' },
			windows: { state: 'waiting', currentApp: null, phase: null },
			ubuntu: { state: 'waiting', currentApp: null, phase: null },
			nas1: { state: 'waiting', currentApp: null, phase: null },
		},
		results: [],
	};
}

/** The retry of updateJob(): only the failed row, on its computer. */
export function retryJob() {
	return {
		id: '0123abcd-1111-4000-8000-00000000abcd',
		state: 'completed',
		startedAt: at(-2),
		finishedAt: at(-1),
		activePlatform: null,
		expectedResults: 1,
		scope: { nas1: ['antigravity-cli'] },
		hosts: { nas1: { state: 'done', currentApp: null, phase: null } },
		results: [{
			platform: 'nas1', appId: 'antigravity-cli', appLabel: 'Antigravity CLI',
			status: 'updated', previousVersion: '1.5.8', version: '1.5.9',
			message: 'Updated and restarted running instances.',
		}],
	};
}

const regAccount = (id, provider, more = {}) => ({ id, provider, actions: { remove: true, signInAgain: true, replaceKey: true, recheck: true }, removeRefusal: null, ...more });

/** The fake server's state and every request the page made to it. */
export function fakeServer(over = {}) {
	const s = {
		requests: [],
		jobs: new Map(),
		trash: [{ trashId: 'tr_0123456789abcdef', provider: 'claude', label: 'old-profile', state: 'trashed', trashedAt: at(-60 * 24), purgeAfter: at(60 * 24 * 29) }],
		removed: new Set(),
		labels: new Map(),
		// the owner's display emails (PATCH {email}); shown as ownerEmail where the provider reports none
		emails: new Map(),
		// accounts a check adds to the dashboard and the registry
		extra: [],
		runningJobs: [],
		rich: false,
		loginsStep3: false,
		update: null,
		...over,
	};
	const registry = () => ({
		providers: [],
		accounts: [...dashboard({ rich: s.rich, loginsStep3: s.loginsStep3 }).accounts, ...s.extra].map((a) => regAccount(a.id, a.provider,
			// The live logins: only their Remove is refused (they sign in again in place).
			a.id === 'codex:one' || a.id === 'antigravity:a1' ? { removeRefusal: 'account_active' }
				: a.provider === 'kimi-code' ? { credential: { kind: 'aac-key', last4: '9f3a' } } : {}))
			.filter((a) => !s.removed.has(a.id)),
		jobs: s.runningJobs,
		trash: s.trash,
	});
	const json = (status, payload) => ({ status, contentType: 'application/json', body: JSON.stringify(payload) });
	const routes = [
		['GET', /^\/api\/accounts\/dashboard$/, () => {
			const d = dashboard({ rich: s.rich, loginsStep3: s.loginsStep3 });
			d.accounts = [...d.accounts, ...s.extra.map((a) => ({ ...a }))].filter((a) => !s.removed.has(a.id));
			for (const a of d.accounts) if (s.labels.has(a.id)) a.label = s.labels.get(a.id);
			for (const a of d.accounts) if (!a.email && s.emails.has(a.id)) a.ownerEmail = s.emails.get(a.id);
			return json(200, d);
		}],
		['GET', /^\/api\/accounts\/registry$/, () => json(200, registry())],
		// These launchers are configured in the synthetic dashboard, not in the test server's empty home.
		['GET', /^\/api\/claude\/desktop-profiles$/, () => json(200, {
			profiles: dashboard({ rich: s.rich }).accounts
				.filter((account) => !s.removed.has(account.id) && account.capabilities.claudeProfileId)
				.map((account) => ({
					id: account.capabilities.claudeProfileId,
					email: account.email,
					mac: { canOpen: account.capabilities.claudePlatforms.includes('mac') },
					windows: { canOpen: account.capabilities.claudePlatforms.includes('windows') },
				})),
		})],
		['GET', /^\/api\/antigravity\/profiles$/, () => json(200, { schemaVersion: 1, hostId: 'ubuntu', activationSupported: false, profiles: [] })],
		// Details reads the account's reset inventory; these fixture accounts hold none.
		['GET', /^\/api\/accounts\/[^/]+\/reset-claims$/, () => json(200, { status: 'ok', observedAtMs: Date.now(), grants: [], history: [], pendingAttempt: null })],
		['GET', /^\/api\/app-updates\/status$/, () => json(200, { job: s.update })],
		['POST', /^\/api\/app-updates\/start$/, () => {
			// A second start while one runs is refused with the running job (the frame's 409 path).
			if (s.update && s.update.state === 'running') return json(409, { error: 'Already running', job: s.update });
			s.update = runJob();
			return json(202, { job: s.update });
		}],
		['POST', /^\/api\/app-updates\/retry$/, () => { s.update = retryJob(); return json(202, { job: s.update }); }],
		['POST', /^\/api\/app-updates\/cancel$/, () => {
			if (s.update && s.update.state === 'running') { s.update = { ...s.update, cancelRequested: true }; return json(202, { job: s.update, cancelling: true }); }
			return json(200, { job: s.update, cancelling: false });
		}],
		['GET', /^\/api\/auth\/devices$/, () => json(200, { devices: s.rich ? [
			{ id: 'dev-mac-1', name: 'MacBook tray', platform: 'mac', appVersion: '3.2.0', pairedAt: at(-60 * 24 * 9), lastSeenAt: at(-3), lastSeenAddress: '192.168.10.31', idleExpiresAt: at(60 * 24 * 80) },
			{ id: 'dev-win-1', name: 'Windows PC tray', platform: 'windows', appVersion: '3.2.0', pairedAt: at(-60 * 24 * 20), lastSeenAt: at(-60 * 5), lastSeenAddress: '192.168.10.40' },
		] : [] })],
		['POST', /^\/api\/accounts\/add$/, (body) => {
			if (body.provider === 'codex') {
				const job = { id: 'job_0123456789abcdef', provider: 'codex', kind: 'device-code', mode: 'add', state: 'starting', profileName: body.profileName, verification: null, result: null, error: null };
				const waiting = { ...job, state: 'waiting', verification: { url: 'https://auth.openai.com/codex/device', userCode: 'ABCD-12345', expiresAt: at(14) } };
				s.jobs.set(job.id, [waiting, waiting, { ...job, state: 'succeeded', verification: null, result: { accountId: `codex:${body.profileName}`, email: 'new.codex@example.invalid', plan: 'plus' } }]);
				return json(202, { job });
			}
			if (body.provider === 'kimi-code') return json(200, { check: 'ok', account: { id: 'kimi-code:k2', credential: { last4: '7c2e' } } });
			return json(400, { error: 'not in this fixture' });
		}],
		['POST', /^\/api\/accounts\/(codex%3A[^/]+)\/signin-again$/, (_b, m) => {
			// The live Codex login signs in again in place like any other profile (switching was retired).
			const accountId = decodeURIComponent(m[1]);
			const job = { id: 'job_00000000000000aa', provider: 'codex', kind: 'device-code', mode: 'signin-again', accountId, state: 'starting', profileName: accountId.slice(6), verification: null, result: null, error: null };
			const waiting = { ...job, state: 'waiting', verification: { url: 'https://auth.openai.com/codex/device', userCode: 'WXYZ-67890', expiresAt: at(14) } };
			s.jobs.set(job.id, [waiting]);
			return json(202, { job });
		}],
		['POST', /^\/api\/accounts\/(antigravity%3A[^/]+)\/signin-again$/, (_b, m) => {
			// The live Antigravity login signs in again in place too: a supervised CLI job.
			const accountId = decodeURIComponent(m[1]);
			const job = { id: 'job_00000000000000ab', provider: 'antigravity', kind: 'supervised-cli', mode: 'signin-again', accountId, state: 'starting', profileName: 'a1', verification: null, result: null, error: null };
			const awaiting = { ...job, state: 'awaiting_code', verification: { url: 'https://accounts.google.com/o/oauth2/auth?fixture=a1', userCode: null, expiresAt: at(14) } };
			s.jobs.set(job.id, [awaiting]);
			return json(202, { job });
		}],
		['GET', /^\/api\/accounts\/signin-jobs\/([^/]+)$/, (_b, m) => {
			const list = s.jobs.get(m[1]) || [];
			const next = list.length > 1 ? list.shift() : list[0];
			return next ? json(200, next) : json(404, { code: 'not_found' });
		}],
		['POST', /^\/api\/accounts\/signin-jobs\/([^/]+)\/code$/, (_b, m) => {
			const job = { ...((s.jobs.get(m[1]) || [])[0] || {}), state: 'verifying' };
			s.jobs.set(m[1], [job]);
			return json(200, job);
		}],
		['POST', /^\/api\/accounts\/signin-jobs\/([^/]+)\/cancel$/, (_b, m) => json(200, { ...((s.jobs.get(m[1]) || [])[0] || {}), state: 'cancelled' })],
		['POST', /^\/api\/accounts\/([^/]+)\/remove$/, (body, m) => {
			const id = decodeURIComponent(m[1]);
			if (!body.confirmationToken) return json(200, { confirmation: { token: `tok-remove-${id}`, effects: ['Its saved Codex login is deleted.'] } });
			if (body.confirmationToken !== `tok-remove-${id}`) return json(409, { code: 'confirmation_invalid', error: 'That confirmation is no longer valid.' });
			s.removed.add(id);
			return json(200, { removed: true });
		}],
		['POST', /^\/api\/accounts\/trash\/([^/]+)\/restore$/, (body, m) => {
			if (!body.confirmationToken) return json(200, { confirmation: { token: 'tok-restore', effects: ['Its Claude data moves back on Mac and Windows.'] } });
			s.trash = s.trash.filter((t) => t.trashId !== m[1]);
			return json(200, { restored: true, accountId: 'claude:old-profile' });
		}],
		// The rename route (PATCH /api/accounts/:id): the server's label rule, kept in s.labels.
		// PATCH /api/accounts/visibility and /api/accounts/preferences are its neighbours, never renamed here.
		['PATCH', /^\/api\/accounts\/(?!visibility$|preferences$)([^/]+)$/, (body, m) => {
			const id = decodeURIComponent(m[1]);
			const label = typeof body?.label === 'string' ? body.label.trim() : '';
			if (!label || [...label].length > 48) return json(400, { code: 'invalid_body', error: 'That was not accepted' });
			// a name the fixture refuses the way the server refuses a rename during another change
			if (label === 'Busy name') return json(409, { code: 'activation_running', error: 'Another change to these saved logins is running. Wait for it to finish.' });
			// the owner's display email, as the server takes it: registry accounts only, a plain shape, empty or null clears
			if ('email' in (body || {})) {
				if (/^(claude|codex|antigravity):/.test(id)) return json(400, { code: 'email_from_provider', error: 'This account\'s email comes from its provider, so it cannot be edited here.' });
				const email = typeof body.email === 'string' ? body.email.trim() : '';
				if (email && !/^[^@\s]+@[^@\s]+\.[^@\s.]+$/.test(email)) return json(400, { code: 'invalid_email', error: 'That email does not look like name@example.com.' });
				if (email) s.emails.set(id, email); else s.emails.delete(id);
			}
			s.labels.set(id, label);
			return json(200, { account: { id, label } });
		}],
	];
	return { s, routes };
}

/** Answers the fake server's routes in the page (and its iframes); anything else goes to the real test server. */
export async function serve(t, server) {
	await t.page.route((u) => new URL(u).pathname.startsWith('/api/'), async (route) => {
		const req = route.request();
		const url = new URL(req.url());
		if (req.method() === 'GET' && url.pathname === '/api/views/details') {
			const read = (path) => {
				const [, re, answer] = server.routes.find(([method, pattern]) => method === 'GET' && pattern.test(path));
				return JSON.parse(answer({}, path.match(re)).body);
			};
			const dashboard = read('/api/accounts/dashboard');
			const { schemaVersion, hostId, profiles: inventory } = read('/api/antigravity/profiles');
			const view = url.searchParams.get('at') === dashboard.updatedAt
				? await t.app.detailsView({
					id: url.searchParams.get('id'),
					dashboard,
					profiles: read('/api/claude/desktop-profiles').profiles,
					antigravity: { schemaVersion, hostId, profiles: inventory },
					contextHeader: req.headers()['x-aac-home-context'],
					platform: url.searchParams.get('platform'),
				})
				: null;
			await route.fulfill(view ? { json: view } : {
				status: 404, json: { error: 'No account view is available.' },
			});
			return;
		}
		let body = {};
		try { body = req.postData() ? JSON.parse(req.postData()) : {}; } catch {}
		for (const [method, re, answer] of server.routes) {
			const m = url.pathname.match(re);
			if (req.method() === method && m) {
				server.s.requests.push({ method, path: url.pathname, body });
				await route.fulfill(answer(body, m));
				return;
			}
		}
		await route.continue();
	});
}

/** Requests the page sent that change something (everything but GET). */
export const changes = (server) => server.s.requests.filter((r) => r.method !== 'GET');
