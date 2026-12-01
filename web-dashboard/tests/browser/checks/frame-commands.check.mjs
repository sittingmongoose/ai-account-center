// The app frame and its dashboard controller (public/frame-dashboard.mjs, G5; before it, the dashboard in a hidden
// iframe, fix round 1 of the frame review, 54113ba2): the frame's commands reach the controller however early they are
// given, Sign out ends the session even while the controller is still loading, and a session the server ended brings
// the frame's sign-in with the right reason, whichever page noticed.
// Real test server and sign-in (the kit's temporary home); the update endpoint is answered in the page, so no app
// update ever runs.

const MENU = '.shell button[aria-label="Account"]:visible';
const REFRESH = '.shell button[aria-label="Refresh"]:visible';
const UPDATE = '.chrome .upd-btn:visible, .topbar button[aria-label="Update apps"]:visible';
const HOME_TAB = '.chrome .nav a[href="/app/home"]:visible, .tabbar a[href="/app/home"]:visible';

async function open(t, tab, beforeNavigate) {
	const width = Number(t.args.width) || 1440;
	const height = Number(t.args.height) || 900;
	await t.newContext({ viewport: { width, height }, isMobile: width < 900, hasTouch: width < 900, serviceWorkers: 'block' });
	await t.app.signIn();
	await beforeNavigate?.();
	await t.goto(`/app/${tab}?e2e`, { settleMs: 300 });
	await t.until(`${tab}: the frame is drawn, signed in`, () => !!document.querySelector('.shell') && !document.querySelector('.signin-card') && !document.querySelector('.boot-splash'), null, { timeout: 30000, hard: true });
}

/** Whether the server still knows this browser's session. */
const serverSignedIn = (t) => t.page.evaluate(async () => (await (await fetch('/api/auth/check', { credentials: 'same-origin' })).json()).authenticated === true);

/** Polls a condition read in the test (not the page) for up to `ms`. */
async function eventually(t, read, ok, ms = 8000) {
	let value;
	for (let waited = 0; waited <= ms; waited += 250) {
		value = await read();
		if (ok(value)) return value;
		await t.page.waitForTimeout(250);
	}
	return value;
}

const dashboardSignedIn = () => {
	try { return window.aacFrameDashboard?.state?.().authenticated === true; } catch { return false; }
};

/** The server ends the session behind the frame's back (the same call Sign out makes, from the test). */
async function endOnServer(t) {
	const status = await t.page.evaluate(async () => (await fetch('/api/auth/logout', { method: 'POST', credentials: 'same-origin', headers: { 'content-type': 'application/json' }, body: '{}' })).status);
	return t.check('the server ended the session', status === 200 && !(await serverSignedIn(t)), `logout answered ${status}`);
}

const frameState = (t) => t.page.evaluate(() => ({
	signedIn: window.aacFrameSession?.view?.().signedIn ?? null,
	form: !!document.querySelector('.signin-card'),
	banner: document.querySelector('.signin-banner')?.innerText.replace(/\s+/g, ' ').trim() || '',
}));

export const tests = {
	async 'frame: a Scoreboard read the server refuses brings the sign-in'(t) {
		const scoreboard = (url) => new URL(url).pathname === '/api/scoreboard';
		let releaseRead;
		const sessionEnded = new Promise((resolve) => { releaseRead = resolve; });
		let firstRead = true;
		try {
			await open(t, 'scoreboard', () => t.page.route(scoreboard, async (route) => {
				// Let the first read populate the page. Hold every subsequent read until after logout.
				if (!firstRead) await sessionEnded;
				firstRead = false;
				await route.continue();
			}));
			await t.until('the Scoreboard has read once', () => !!document.querySelector('.chrome .status-line b')?.textContent, null, { timeout: 30000, hard: true });
			// A poll may have started this read already. In either case the real server must refuse it.
			await t.page.click(REFRESH);
			await endOnServer(t);
			const refused = t.page.waitForResponse((r) => scoreboard(r.url()) && r.status() === 401, { timeout: 15000 });
			releaseRead();
			await refused;
		} finally {
			releaseRead();
			await t.page.unroute(scoreboard);
		}
		const state = await eventually(t, () => frameState(t), (s) => s.signedIn === false && s.form, 5000);
		await t.check('the frame signs out and shows its sign-in, with the reason', state.signedIn === false && state.form && /^Your session ended|^Signed out after/.test(state.banner), JSON.stringify(state));
		await t.noConsoleErrors('console: only the refused read', { allow: [/status of 401/] });
		await t.app.provokedRequests([/\/api\/scoreboard$/], 'the refused Scoreboard read (401)');
	},

	async 'frame: Sign out while the dashboard is still loading ends the session'(t) {
		await open(t, 'status');
		await t.page.waitForSelector('.status-grid, .q-card');
		// Hold the first dashboard read until after sign-out.
		let release;
		let asked = false;
		const gate = new Promise((resolve) => { release = resolve; });
		const homeRead = (u) => ['/api/accounts/dashboard', '/api/views/home'].includes(new URL(u).pathname);
		let aborted = false;
		t.page.on('requestfailed', (request) => {
			if (homeRead(request.url()) && request.failure()?.errorText === 'net::ERR_ABORTED') {
				aborted = true;
			}
		});
		await t.page.route(homeRead, async (route) => {
			asked = true;
			await gate;
			// A stopped controller aborts the browser's pending request.
			await route.continue().catch(() => {});
		});
		await t.page.click(HOME_TAB);
		await eventually(t, async () => asked, (a) => a === true, 5000);
		await t.check('Home asked for its readings (held here)', asked);
		await t.page.click(MENU);
		await t.page.locator('.acct-menu .menu-item', { hasText: 'Sign out' }).click();
		const ended = await eventually(t, () => serverSignedIn(t), (signedIn) => signedIn === false);
		const state = await eventually(t, () => frameState(t), (s) => s.form, 3000);
		release();
		await t.check('Sign out ends the server session while the read is held', ended === false, `server signed in: ${ended}`);
		await t.check('and the frame shows its sign-in, saying so', state.form && state.signedIn === false, JSON.stringify(state));
		await t.page.waitForTimeout(1500);
		await t.check('the session stays ended once the read is released', !(await serverSignedIn(t)));
		await t.check('the old controller is stopped', await t.page.evaluate(() => { const s = window.aacFrameDashboard?.state?.(); return !s || (s.stopped || !s.started); }));
		await t.check('sign-out aborted the held read', aborted);
		await t.app.provokedRequests(
			[/\/api\/(?:accounts\/dashboard|views\/home)\?.*refresh=false$/],
			'the held dashboard read cancelled at sign-out'
		);
	},

	async 'frame: the first Update apps click reaches the dashboard'(t) {
		await open(t, 'status');
		let starts = 0;
		await t.page.route((u) => new URL(u).pathname === '/api/app-updates/start', async (route) => {
			starts++;
			await route.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify({ job: { state: 'done', results: [] } }) });
		});
		// The controller is not loaded yet: this click loads it and must still count.
		await t.page.click(UPDATE);
		await t.until('the dashboard signed in', dashboardSignedIn, null, { timeout: 60000, hard: true });
		const first = await eventually(t, async () => starts, (n) => n >= 1, 5000);
		await t.page.waitForTimeout(800);
		await t.check('the first click starts one update job', first === 1 && starts === 1, `starts after the first click: ${starts}`);
		await t.equal('and the frame is on Accounts & Settings', await t.page.evaluate(() => location.pathname), '/app/accounts');
		await t.page.click(UPDATE);
		const second = await eventually(t, async () => starts, (n) => n >= 2, 5000);
		await t.page.waitForTimeout(800);
		await t.check('a second click starts one more, never a repeat', second === 2 && starts === 2, `starts after the second click: ${starts}`);
		await t.check('no dashboard page exists that could restart and send it again', await t.page.evaluate(() => !document.querySelector('iframe')));
	},

	async 'frame: when the dashboard finds the session ended, the frame says why'(t) {
		await open(t, 'home');
		await t.until('the dashboard signed in', dashboardSignedIn, null, { timeout: 60000, hard: true });
		// Its first reading is in (the header shows its time): that reading records when the session was last seen,
		// and must not land after the time planted below.
		await t.until('the dashboard has read once', () => !!document.querySelector('.chrome .status-line b')?.textContent, null, { timeout: 30000, hard: true });
		// The session was last used longer ago than any session lasts; the dashboard is the page that notices.
		await t.page.evaluate(() => localStorage.setItem('aac-session-seen-at', String(Date.now() - 400 * 24 * 3600 * 1000)));
		await endOnServer(t);
		await t.page.click(REFRESH);
		const state = await eventually(t, () => frameState(t), (s) => s.form && !!s.banner, 10000);
		await t.check('the frame says how long sessions last, as the dashboard found', state.form && /^Signed out after /.test(state.banner), JSON.stringify(state));
		await t.noConsoleErrors('console: only the refused reads', { allow: [/status of 401/] });
		await t.app.provokedRequests([/\/api\/views\/home\?/], "the ended session's Home read (401)");
	},

	// Fix round 2 (recheck of 36a0b2cf): a mutation is never sent twice. With no dashboard page there is no restart to
	// send it again; what a page may run is still the seam's allowlist (frame-seam.mjs PAGE_ACTIONS).
	async 'frame: only page action kinds run; the header commands and sign-out never go that way'(t) {
		await open(t, 'home');
		await t.until('the dashboard signed in', dashboardSignedIn, null, { timeout: 60000, hard: true });
		let starts = 0;
		await t.page.route((u) => new URL(u).pathname === '/api/app-updates/start', async (route) => {
			starts++;
			await route.fulfill({ json: { job: { state: 'done', results: [] } } });
		});
		const ran = await t.page.evaluate(() => ['update-apps', 'logout', 'navigate', 'login', 'theme'].map((k) => window.aacFrameDashboard.act(k, '')));
		await t.page.waitForTimeout(1000);
		await t.equal('none of them is a page action', ran, [false, false, false, false, false]);
		await t.equal('no update started', starts, 0);
		await t.check('still signed in', await serverSignedIn(t));
	},

	async 'frame: a slow logout makes one server request'(t) {
		await open(t, 'home');
		await t.until('the dashboard signed in', dashboardSignedIn, null, { timeout: 60000, hard: true });
		await t.until('the dashboard has read once', () => !!document.querySelector('.chrome .status-line b')?.textContent, null, { timeout: 30000, hard: true });
		let calls = 0;
		let release;
		const gate = new Promise((resolve) => { release = resolve; });
		// The logout reaches the server (the session ends), and only its answer is held for 11 s.
		await t.page.route((u) => new URL(u).pathname === '/api/auth/logout', async (route) => {
			calls++;
			const response = await route.fetch();
			if (calls === 1) await gate;
			await route.fulfill({ response }).catch(() => {});
		});
		await t.page.click(MENU);
		await t.page.locator('.acct-menu .menu-item', { hasText: 'Sign out' }).click();
		// B-7: count requests while the answer is held, across a condition (the first request), then
		// watch a bounded window for growth. The old 11.5 s nap could miss a retry that started after
		// it and said nothing about the requests it did not see.
		const firstDeadline = Date.now() + 5000;
		while (calls === 0 && Date.now() < firstDeadline) await t.page.waitForTimeout(50);
		await t.equal('the Sign out reached the server once', calls, 1);
		const holdEnd = Date.now() + 5000;
		while (Date.now() < holdEnd) await t.page.waitForTimeout(250);
		await t.equal('one Sign out, one logout request while its answer is held', calls, 1);
		release();
		const state = await eventually(t, () => frameState(t), (s) => s.form, 5000);
		await t.equal('still one logout request', calls, 1);
		await t.check('the frame followed the server: signed out, with its sign-in', state.signedIn === false && state.form, JSON.stringify(state));
		await t.check('and the session is ended', !(await serverSignedIn(t)));
		// While the logout answer is held, the session is already ended on the server, so the
		// frame's /ws connection may fail one upgrade before its check-gated retry asks
		// /api/auth/check and stops (hints.rs). That is the page's honest attempt, not a fault:
		// allow exactly those lines here (this call consumes them; other tests still fail on them).
		await t.noConsoleErrors('console: only the reset socket retrying while signed out', { allow: [/WebSocket connection to 'ws:\/\/127\.0\.0\.1:\d+\/ws' failed: HTTP Authentication failed/] });
	},
};
