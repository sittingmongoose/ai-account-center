// Claude sign-in renewal on the dashboard (dashboard payload `claudeSignIns`, written by the
// Rust renewal job): the Claude header says when a person is needed, a notice is raised once,
// each Claude row names its renewal state, and Details lists the job, the browser session and
// every computer's sign-in. In the app frame (ported from the classic canvas when Slint was
// retired). Synthetic accounts and emails only.
const NOW = Date.parse('2026-11-03T15:00:00Z');
const at = (hours) => new Date(NOW + hours * 3600_000).toISOString().replace(/\.\d{3}Z$/, 'Z');

const quota = (key, label, used, minutes) => ({
	key, label, usedPercent: used, remainingPercent: 100 - used, resetAt: at(2), windowMinutes: minutes,
});
const account = (id, email, plan) => ({
	id, provider: 'claude', providerLabel: 'Claude', label: email, email, plan,
	platform: 'mac', host: 'mac', source: 'fixture', status: 'ok', message: null,
	fetchedAt: at(-0.05), sampledAt: at(-0.05), isActive: false, hidden: false, trayHidden: false,
	windows: [quota('five_hour', 'Five-hour usage', 30, 300), quota('seven_day', 'Weekly usage', 20, 10080)],
	capabilities: {}, signInNeeded: [],
});
const signIn = (host, profile, email, endsInDays, extra = {}) => ({
	host, profile, email, state: 'ok', signInEndsAt: at(endsInDays * 24), logoutAt: at(endsInDays * 24 + 5),
	renewFrom: at((endsInDays - 4) * 24), autoRenew: true, lastRenewAt: at(-24), lastResult: 'renewed',
	nextVerifyAt: null, retryAfter: null, reverts: 0, readAt: at(-0.1), ...extra,
});

const FIXTURE = {
	schemaVersion: 1,
	updatedAt: at(-0.02),
	accounts: [account('claude-1', 'one@example.invalid', 'max'), account('claude-2', 'two@example.invalid', 'pro')],
	claudeSignIns: {
		runner: 'mac', runnerVersion: '1.0.0', generatedAt: at(-0.1), stale: false, renewWithinHours: 96,
		needsYou: [{
			email: 'two@example.invalid', reason: 'captcha',
			how: 'Solve the CAPTCHA in the Chrome window for two@example.invalid on the Mac; renewal carries on by itself after.',
			since: at(-0.2),
		}],
		hosts: [{ host: 'mac', readAt: at(-0.1), error: null }, { host: 'nas1', readAt: at(-0.1), error: null }],
		signIns: [
			signIn('mac', 'one', 'one@example.invalid', 27),
			signIn('nas1', 'one', 'one@example.invalid', 29),
			signIn('windows', 'default', 'one@example.invalid', 26, { lastResult: 'end_not_moved', lastRenewAt: null }),
			signIn('mac', 'two', 'two@example.invalid', 2, { lastResult: 'waiting_for_you' }),
		],
		browserSessions: [
			{ email: 'one@example.invalid', signedIn: true, sessionEndsAt: at(24 * 27), checkedAt: at(-1), visitExtends: null },
			{ email: 'two@example.invalid', signedIn: false, sessionEndsAt: null, checkedAt: at(-1), visitExtends: null },
		],
	},
};

const toasts = (t) => t.page.evaluate(() => (globalThis.__aacToasts || []).map((item) => item.title));

/** Nothing on the page runs past the right edge, and the page does not scroll sideways. */
const noSideways = async (t, name) => t.check(name, await t.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1));

export const tests = {
	async 'sign-in renewal: header, notice, rows and Details'(t) {
		// A clean context with service workers blocked: the run's shared context may already
		// have an active worker from an earlier test, and sw.js passes /api requests through
		// its own fetch, which page.route cannot intercept — the stubs would be bypassed and
		// the fixture's rows/notice would never render (TOOL-ISSUES 77's sequence leak, the
		// same root cause as live-updates' film test). The worker is not this check's subject.
		await t.newContext({ viewport: { width: 1920, height: 1080 }, deviceScaleFactor: 1, serviceWorkers: 'block' });
		await t.app.stub('/api/accounts/dashboard', FIXTURE);
		// Accounts draws the registry too: answered empty, so only the fixture's accounts are on the page
		await t.app.stub('/api/accounts/registry', { providers: [], accounts: [], jobs: [], trash: [] });
		await t.app.noResets();
		await t.viewport(1920, 1080);
		await t.app.open({ page: 'home' });
		await t.page.waitForSelector('.route:not([hidden]) .page.home .hsec', { timeout: 30000 });
		await t.step('a notice names the account that needs a person, once', async () => {
			await t.until('the notice was raised', () => (globalThis.__aacToasts || []).length > 0);
			const titles = (await toasts(t)).filter((title) => title.startsWith('Claude sign-in needs you'));
			if (titles.length !== 1 || !titles[0].includes('two@example.invalid')) {
				throw new Error(`expected one sign-in notice for two@example.invalid, got ${JSON.stringify(titles)}`);
			}
		});
		await t.shot('home-signin-renewal',
			'Claude header ends "1 sign-in step needs you" (warning tone); row metas read "Auto-renews · next end ..." and "Sign-in renewal needs you"; the red notice names two@example.invalid');
		await t.audit('home with sign-in renewal');
		await noSideways(t, 'no sideways scroll with sign-in renewal lines');
		// The Accounts page rows open the same Details as Home's.
		await t.app.open({ page: 'accounts' });
		await t.until('both Claude rows are on the Accounts page', () => document.querySelectorAll('.route:not([hidden]) .acc-item[data-row^="claude-"]').length === 2, null, { timeout: 30000 });
		for (const id of ['claude-1', 'claude-2']) {
			await t.page.click(`.route:not([hidden]) .acc-item[data-row="${id}"] .acc-email`);
			await t.page.waitForSelector('.details', { timeout: 10000 });
			await t.page.waitForTimeout(500);
			await t.crop(`details-${id}`, '.details',
				`Details for ${id}: Needs you (two only), Sign-in renewal, Browser session, then one "Sign-in · <computer>" line per profile with its end and renewal state`);
			await noSideways(t, `no sideways scroll with Details open for ${id}`);
			await t.page.keyboard.press('Escape');
			await t.until('Details closed', () => !document.querySelector('.details'), null, { timeout: 5000 });
		}
	},
	async 'sign-in renewal: the Details Sign-ins table fits at phone, Duo and desktop widths (N3)'(t) {
		const shift = Date.now() - NOW;
		const live = JSON.parse(JSON.stringify(FIXTURE).replace(/"(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ)"/g,
			(_, iso) => JSON.stringify(new Date(Date.parse(iso) + shift).toISOString().replace(/\.\d{3}Z$/, 'Z'))));
		const widest = live.claudeSignIns.signIns.find((row) => row.host === 'nas1');
		widest.profile = 'jmtashjian';
		widest.lastResult = 'signin_no_email_box';
		const duoScreen = { width: 466, height: 678 };
		const poses = [
			{ name: 'phone-390', viewport: { width: 390, height: 844 }, mobile: true, safe: '' },
			{ name: 'duo-folded', viewport: { width: 466, height: 678 }, mobile: true, screen: duoScreen, safe: '0,84,34,0' },
			{ name: 'duo-open-landscape', viewport: { width: 951, height: 669 }, mobile: true, screen: duoScreen, safe: '0,84,34,0' },
			{ name: 'desktop-1920', viewport: { width: 1920, height: 1080 }, mobile: false, safe: '' },
		];
		for (const pose of poses) await t.step(pose.name, async () => {
			await t.newContext({ viewport: pose.viewport, ...(pose.screen ? { screen: pose.screen } : {}), ...(pose.mobile ? { isMobile: true, hasTouch: true } : {}), deviceScaleFactor: 1, serviceWorkers: 'block' });
			await t.app.stub('/api/accounts/dashboard', live);
			await t.app.stub('/api/accounts/registry', { providers: [], accounts: [], jobs: [], trash: [] });
			await t.app.noResets();
			await t.app.open({ page: 'accounts', ...(pose.safe ? { query: `safe=${pose.safe}` } : {}) });
			await t.until('the Claude row is on the Accounts page', () => !!document.querySelector('.route:not([hidden]) .acc-item[data-row="claude-1"]'), null, { timeout: 30000, hard: true });
			await t.page.click('.route:not([hidden]) .acc-item[data-row="claude-1"] .acc-email');
			const block = t.page.locator('[data-probe="details-signins"]');
			await block.waitFor({ state: 'visible', timeout: 15000 });
			await block.scrollIntoViewIfNeeded();
			await t.page.waitForTimeout(400);
			const fit = await block.evaluate((section) => {
				const body = section.closest('.dt-body');
				const pad = parseFloat(getComputedStyle(body).paddingRight) || 0;
				const edge = body.getBoundingClientRect().right - pad;
				const table = section.querySelector('table');
				const cut = [];
				const split = [];
				const walker = document.createTreeWalker(section, NodeFilter.SHOW_TEXT);
				for (let n = walker.nextNode(); n; n = walker.nextNode()) {
					if (!n.textContent.trim() || !n.parentElement.getClientRects().length) continue;
					const whole = document.createRange();
					whole.selectNodeContents(n);
					for (const r of whole.getClientRects()) if (r.width && r.right > edge + 0.5) cut.push(`${n.textContent.trim()} ${Math.round(r.right)}>${Math.round(edge)}`);
					for (const m of n.textContent.matchAll(/\S+/g)) {
						const range = document.createRange();
						range.setStart(n, m.index);
						range.setEnd(n, m.index + m[0].length);
						const tops = new Set([...range.getClientRects()].filter((r) => r.width > 0).map((r) => Math.round(r.top)));
						if (tops.size > 1) split.push(m[0]);
					}
				}
				return {
					edge, tableRight: table.getBoundingClientRect().right, tableScroll: table.scrollWidth, sectionWidth: section.clientWidth,
					problems: [...section.querySelectorAll('small.w-crit')].map((el) => el.textContent), cut, split,
				};
			});
			const facts = JSON.stringify(fit);
			await t.check(`${pose.name}: the widest sign-in problem is in the fixture`, fit.problems.includes('Last try: signin no email box'), facts, { hard: true });
			await t.check(`${pose.name}: the Sign-ins table stays inside the sheet padding`, fit.tableRight <= fit.edge + 0.5 && fit.tableScroll <= fit.sectionWidth + 1, facts);
			await t.check(`${pose.name}: no Sign-ins header, word or date runs past the sheet padding`, fit.cut.length === 0, facts);
			await t.check(`${pose.name}: no word in the Sign-ins block splits across lines`, fit.split.length === 0, facts);
			await t.crop(`details-signins-${pose.name}`, '[data-probe="details-signins"]', `Details Sign-ins at ${pose.name}: "1 of 3 good" and RENEWS end inside the padding; the problem note wraps under the computer; ends wrap between day and time`);
			await noSideways(t, `${pose.name}: no sideways scroll with Details open`);
		});
	},

	async 'Claude Open: Details follows the served job and sends one POST'(t) {
		for (const width of [402, 1920]) {
			await t.newContext({
				viewport: { width, height: width === 402 ? 874 : 1080 },
				isMobile: width === 402, hasTouch: width === 402,
				deviceScaleFactor: 1, serviceWorkers: 'block',
			});
			const dashboard = structuredClone(FIXTURE);
			dashboard.accounts[0].capabilities.claudeProfileId = 'one';
			const profile = {
				id: 'one', email: 'one@example.invalid',
				mac: { canOpen: true }, windows: { canOpen: false },
				openOperation: null,
			};
			let posts = 0;
			let polls = 0;
			let finish = false;
			const op = { id: 'op_fixture', platform: 'mac', state: 'copying', confirmedCount: 3, totalCount: 18 };
			await t.app.stub('/api/accounts/dashboard', dashboard);
			await t.app.stub('/api/antigravity/profiles', { schemaVersion: 1, hostId: 'ubuntu', profiles: [] });
			await t.app.stub('/api/claude/desktop-profiles', { profiles: [profile] });
			await t.page.route((u) => new URL(u).pathname === '/api/claude/desktop-profiles/one/open', async (route) => {
				posts++;
				await t.equal(`${width}: Open requests the asynchronous response`, route.request().headers().prefer, 'respond-async');
				profile.openOperation = { ...op, state: 'checking', confirmedCount: null, totalCount: null };
				await route.fulfill({ status: 202, json: { id: 'one', operationId: op.id, platform: 'mac', state: 'checking' } });
			});
			await t.page.route((u) => new URL(u).pathname === '/api/claude/desktop-profiles', async (route) => {
				if (posts) {
					polls++;
					profile.openOperation = { ...op, state: finish ? 'opened' : 'copying' };
				}
				await route.fulfill({ json: { profiles: [profile] } });
			});
			await t.app.noResets();
			await t.app.open({ page: 'accounts' });
			await t.page.click('.route:not([hidden]) .acc-item[data-row="claude-1"] .acc-email');
			const details = t.page.locator('.details');
			await details.getByRole('button', { name: 'Open on Mac' }).click();
			await t.until(`${width}: the served sheet shows the job's reported count`, () =>
				document.querySelector('.details')?.textContent.includes('Copying history 3 of 18'),
				null, { timeout: 12000, hard: true });
			finish = true;
			await t.until(`${width}: the completed job leaves the served sheet`, () =>
				!!document.querySelector('.details') && !document.querySelector('.details').textContent.includes('Copying history'),
				null, { timeout: 12000, hard: true });
			await t.equal(`${width}: Open posted once`, posts, 1);
			await t.check(`${width}: the operation was polled to completion`, polls >= 2, String(polls));
		}
	},
};
