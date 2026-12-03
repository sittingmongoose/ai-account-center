import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const FIXTURE = JSON.parse(fs.readFileSync(path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../leptos/fixtures/login-delivery-view.json'), 'utf8'));
const ROWS = '.route:not([hidden]) .lg-plate .ld-row';
const SECRET = 'sk-ant-oat01-TESTONLY-kit-token-000000000000';
const LEAK = /sk-[A-Za-z0-9]|eyJ[A-Za-z0-9_-]{8}|access_?token|refresh_?token|cookie|Bearer |\/home\/|\/Users\/|\.claude\/|\.codex\/|auth\.json/i;

const noSideways = async (t, name) => t.check(name, await t.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1));

const SECURE_ORIGIN = 'https://secure-aac.example';
const authCheck = (secure, destructive = secure) => ({
	authRequired: true,
	authEnabled: true,
	authConfigured: true,
	isLocalAccess: false,
	accessMode: 'login',
	authenticated: true,
	wsAllowed: true,
	username: 'labadmin',
	secureTransport: secure,
	destructiveTransport: destructive,
	secureOrigin: SECURE_ORIGIN,
	trustedLocalNetwork: false,
	connection: { peer: '192.0.2.44', trusted: false, proxied: false },
});

const signedInTransport = async (t, secure, destructive = secure) => {
	await t.newContext({ viewport: { width: 1360, height: 900 }, deviceScaleFactor: 1, serviceWorkers: 'block' });
	await t.app.signIn();
	const transport = { secure, destructive, checks: 0 };
	await t.page.route((u) => new URL(u).pathname === '/api/auth/check', async (route) => {
		if (route.request().method() !== 'GET') return route.continue();
		transport.checks += 1;
		await route.fulfill({ json: authCheck(transport.secure, transport.destructive) });
	});
	return transport;
};

const openFixturePanel = async (t, secure, destructive = secure) => {
	const transport = await signedInTransport(t, secure, destructive);
	await t.app.stub('/api/accounts/logins/delivery', { ...FIXTURE, generatedAt: new Date().toISOString() });
	await t.app.stub('/api/accounts/registry', { providers: [], accounts: [], jobs: [], trash: [] });
	await t.app.noResets();
	await t.app.open({ page: 'accounts' });
	await t.until('the static logins are drawn', (n) => document.querySelectorAll(n).length > 0, ROWS, { timeout: 30000, hard: true });
	if (destructive) {
		await t.until('the transport warning is clear', () => !document.querySelector('[data-probe="ld-transport"]'), null, { timeout: 10000, hard: true });
	} else {
		await t.until('the transport warning is shown', () => !!document.querySelector('[data-probe="ld-transport"]'), null, { timeout: 10000, hard: true });
	}
	return transport;
};

const watchSecretRequests = (t) => {
	const urls = [];
	t.page.on('request', (request) => {
		const text = `${request.url()}
${request.postData() || ''}`;
		if (text.includes(SECRET)) urls.push(request.url());
	});
	return urls;
};

const capturePuts = async (t) => {
	const bodies = [];
	await t.page.route((u) => new URL(u).pathname === '/api/accounts/logins/delivery/put', async (route) => {
		bodies.push(route.request().postData() || '');
		await route.fulfill({ json: { loginId: 'aa00bb11', fingerprint: 'sha256:fedcba9876543210', results: [{ computer: 'ubuntu', state: 'delivered', text: 'Delivered' }] } });
	});
	return bodies;
};

const markNever = (view, ids) => ({ ...view, accounts: view.accounts.map((a) => (ids.includes(a.id) ? { ...a, neverDeliver: true } : a)) });

const serveDeliveryView = async (t, first) => {
	const view = { current: first, reads: 0 };
	await t.page.route((u) => new URL(u).pathname === '/api/accounts/logins/delivery', async (route) => {
		if (route.request().method() !== 'GET') return route.continue();
		view.reads += 1;
		await route.fulfill({ json: { ...view.current, generatedAt: new Date().toISOString() } });
	});
	return view;
};

const NEVER_POSES = [
	{ name: '382', viewport: { width: 382, height: 580 }, screen: { width: 466, height: 678 } },
	{ name: '402', viewport: { width: 402, height: 812 } },
];

const measureNeverLine = () => {
	const plate = document.querySelector('.route:not([hidden]) .lg-plate');
	const line = plate?.querySelector('[data-probe="ld-never"]');
	if (!line) return { missing: true };
	const plateBox = plate.getBoundingClientRect();
	const label = [...line.querySelectorAll('span')].find((el) => el.children.length === 0 && el.textContent.trim() === 'Never delivered:');
	const first = line.querySelector('[data-probe^="ld-never:"]');
	let firstWords = null;
	if (first) {
		const walker = document.createTreeWalker(first, NodeFilter.SHOW_TEXT);
		while (!firstWords && walker.nextNode()) if (walker.currentNode.textContent.includes('@')) firstWords = walker.currentNode;
	}
	let firstLineTop = null;
	if (firstWords) {
		const range = document.createRange();
		range.selectNodeContents(firstWords);
		firstLineTop = range.getClientRects()[0]?.top ?? null;
	}
	const items = [...line.querySelectorAll('[data-probe^="ld-never"]')].filter((el) => el.getClientRects().length).map((el) => ({ probe: el.dataset.probe, pastPlate: Math.round(el.getBoundingClientRect().right - plateBox.right) }));
	return {
		plateScroll: plate.scrollWidth - plate.clientWidth,
		docScroll: document.documentElement.scrollWidth - innerWidth,
		labelTop: label ? Math.round(label.getBoundingClientRect().top) : null,
		firstLineTop: firstLineTop === null ? null : Math.round(firstLineTop),
		past: items.filter((i) => i.pastPlate > 1),
	};
};

const fillSecret = async (t) => {
	await t.until('secure transport unlocks the secret field', () => {
		const el = document.querySelector('[data-probe="ld-secret"]');
		return !!el && !el.disabled;
	}, null, { timeout: 10000, hard: true });
	await t.page.locator('[data-probe="ld-secret"]').fill(SECRET);
};

export const tests = {
	async 'login delivery: the real routes never echo a secret'(t) {
		await t.app.open({ page: 'accounts' });
		const answer = await t.page.evaluate(async () => {
			const r = await fetch('/api/accounts/logins/delivery', { credentials: 'same-origin', cache: 'no-store' });
			return { status: r.status, store: r.headers.get('cache-control'), text: await r.text() };
		});
		await t.check('GET answers the view or an honest 503', [200, 503].includes(answer.status), answer.status);
		await t.check('no-store', /no-store/.test(answer.store || ''), answer.store);
		await t.check('no credential-shaped text in the view', !LEAK.test(answer.text), answer.text.slice(0, 200));
		const post = (body, type = 'application/json') => t.page.evaluate(async ([body, type]) => {
			const r = await fetch('/api/accounts/logins/delivery/put', { method: 'POST', credentials: 'same-origin', headers: { 'content-type': type }, body });
			return { status: r.status, text: await r.text() };
		}, [body, type]);
		const rotating = await post(JSON.stringify({ kind: 'codex-signin', provider: 'claude', account: 'claude:x', secret: SECRET, expiresOn: null, targets: [{ computer: 'ubuntu', expect: 'absent' }], confirm: 'deliver' }));
		await t.check('a rotating sign-in is refused (403 on plain HTTP, else 422 by type)', [403, 422].includes(rotating.status), rotating);
		await t.check('the refusal does not echo the secret', !rotating.text.includes('TESTONLY'), rotating.text);
		const plain = await post('x', 'text/plain');
		await t.check('a write needs JSON', plain.status === 415, plain.status);
		await t.noConsoleErrors('console: only the two refused writes', { allow: [/status of (403|415|422) .*delivery\/put/] });
		await t.app.provokedRequests([/\/api\/accounts\/logins\/delivery\/put$/], 'the malformed and wrong-type puts (422, 415)');
	},

	async 'login delivery: panel on a desktop and a phone, the secret sent once and gone'(t) {
		await t.newContext({ viewport: { width: 1920, height: 1080 }, deviceScaleFactor: 1, serviceWorkers: 'block' });
		await t.app.stub('/api/accounts/logins/delivery', { ...FIXTURE, generatedAt: new Date().toISOString() });
		await t.app.stub('/api/accounts/registry', { providers: [], accounts: [], jobs: [], trash: [] });
		await t.app.noResets();
		const sent = [];
		await t.page.route((u) => new URL(u).pathname === '/api/accounts/logins/delivery/put', async (route) => {
			sent.push(route.request().postData() || '');
			await route.fulfill({ json: { loginId: 'aa00bb11', fingerprint: 'sha256:fedcba9876543210', results: [{ computer: 'mac', state: 'delivered', text: 'Delivered' }] } });
		});
		await t.app.open({ page: 'accounts' });
		await t.until('every delivered login is drawn', (n) => document.querySelectorAll(n).length > 0, ROWS, { timeout: 30000 });
		await t.until('the secure transport read settles', () => !document.querySelector('[data-probe="ld-transport"]'), null, { timeout: 10000, hard: true });
		await t.check('one row per delivered login', await t.page.locator(ROWS).count() === FIXTURE.logins.length);
		await t.check('a fingerprint is shown, never a secret', /sha256:0011223344556677/.test(await t.page.locator(ROWS).first().innerText()));
		await t.check('a computer not read at the last check says so', /Nas1 not checked/.test(await t.page.locator(ROWS).first().innerText()));
		await t.check('a computer holding another value names it', /Mac other value 8899aabb/.test(await t.page.locator(ROWS).nth(1).innerText()));
		await t.check('a login whose computers disagree says so and offers no copy', /Computers disagree/.test(await t.page.locator(ROWS).nth(1).innerText()) && await t.page.locator(ROWS).nth(1).locator('[data-probe="ld-copy"]').count() === 0);
		await t.check('an unreadable file is named', /Ubuntu unreadable file/.test(await t.page.locator(ROWS).nth(2).innerText()));
		await t.check('another computer answering is said, with Trust it', await t.page.locator('[data-probe="ld-other:windows"] [data-probe="ld-trust"]').count() === 1);
		await t.check('a computer answering with another computer\'s key is said, with nothing to press', /Odroid: answers as ubuntu-test, already pinned to another computer/.test(await t.page.locator('[data-probe="ld-other:odroid"]').innerText()) && await t.page.locator('[data-probe="ld-other:odroid"] button').count() === 0);
		await t.check('a long where line wraps instead of being cut', await t.page.locator(`${ROWS} .ld-where`).nth(2).evaluate((el) => el.scrollWidth <= el.clientWidth + 1 && getComputedStyle(el).whiteSpace === 'normal'));
		await t.page.locator('.ld').scrollIntoViewIfNeeded();
		await t.crop('delivery-desktop', '.ld', 'Static logins at 1920: three rows (account, kind, fingerprint, end, where, actions), the expiring one in amber, Copy to the rest only where a computer lacks it; under the first token one line of its profiles per computer');
		await noSideways(t, 'no sideways scroll at 1920');
		await t.page.locator(ROWS).first().locator('[data-probe="ld-replace"]').click();
		await t.check('an unchecked holder cannot be ticked in a replace', await t.page.locator('[data-probe="ld-comp:nas1"]').isDisabled());
		await t.check('the reason is shown', /Nas1.*check computers first/.test(await t.page.locator('.ld-comps').innerText()));
		await t.check('enrolled computers show their host name', /Ubuntu · ubuntu-test/.test(await t.page.locator('.ld-comps').innerText()));
		await t.crop('delivery-replace-unchecked', '.ld', 'Replace form: Nas1 cannot be ticked (not read at the last check: check computers first); Ubuntu and Mac ticked with host names; Windows refused (another computer answered)');
		await t.page.locator('[data-probe="ld-new"]').click();
		await t.check('switching forms rebuilds the form', !(await t.page.locator('[data-probe="ld-kind"]').isDisabled()) && !(await t.page.locator('[data-probe="ld-comp:nas1"]').isDisabled()));
		await t.page.route((u) => new URL(u).pathname === '/api/accounts/logins/delivery/check', (r) => r.fulfill({ json: { ...FIXTURE, generatedAt: new Date().toISOString() } }));
		await t.page.locator('[data-probe="ld-check"]').click();
		await t.until('Check computers closes the open form', () => !document.querySelector('.ld-form'));
		await t.page.locator('[data-probe="ld-new"]').click();
		await t.check('the secret field is a password field', await t.page.locator('[data-probe="ld-secret"]').getAttribute('type') === 'password');
		await t.page.locator('[data-probe="ld-account"]').selectOption('claude:sam');
		await fillSecret(t);
		await t.check('a computer another one answered for cannot be ticked', await t.page.locator('[data-probe="ld-comp:windows"]').isDisabled());
		await t.page.locator('[data-probe="ld-comp:mac"]').check();
		await t.page.locator('[data-probe="ld-review"]').click();
		await t.until('the confirmation is shown', () => !!document.querySelector('[data-probe="ld-confirm"]'));
		await t.check('the confirmation does not show the secret', !(await t.page.locator('[data-probe="ld-confirm"]').innerText()).includes('TESTONLY'));
		await t.crop('delivery-confirm', '.ld', 'The confirmation step: one sentence (write this Claude token to 1 computer; sent once, never shown again), Back and Deliver');
		await t.page.locator('[data-probe="ld-confirm-go"]').click();
		await t.until('the receipt is shown', () => !!document.querySelector('[data-probe="ld-outcome"]'));
		const body = JSON.parse(sent[0] || '{}');
		await t.check('one request carried the secret, with an explicit confirm and what the page showed for Mac', sent.length === 1 && body.secret === SECRET && body.confirm === 'deliver' && body.targets?.length === 1 && body.targets[0].computer === 'mac' && body.targets[0].expect === 'absent', body.confirm);
		await t.check('no page text or field holds the secret after sending', await t.page.evaluate((s) => {
			const values = [...document.querySelectorAll('input, textarea')].map((el) => el.value);
			return !document.documentElement.outerHTML.includes(s) && !values.some((v) => v.includes(s));
		}, SECRET));
		await t.viewport(390, 844);
		await t.page.waitForTimeout(600);
		await noSideways(t, 'no sideways scroll at 390');
		await t.page.locator('.ld').scrollIntoViewIfNeeded();
		await t.crop('delivery-phone', '.ld', 'Static logins at 390: each login in short lines (account | end; kind, fingerprint; where; actions), the first token\'s profiles wrapped under it, small text, no orphaned word');
		await t.audit('accounts with static logins at 390');
	},

	async 'login delivery: insecure transport never receives a secret'(t) {
		await openFixturePanel(t, false);
		const secretRequests = watchSecretRequests(t);
		const note = await t.page.locator('[data-probe="ld-transport"]').innerText();
		await t.check('the secure address is shown', note.includes(SECURE_ORIGIN), note);
		await t.page.locator('[data-probe="ld-new"]').click();
		await t.check('secret entry is disabled on plain HTTP', await t.page.locator('[data-probe="ld-secret"]').isDisabled());
		await t.page.locator('[data-probe="ld-account"]').selectOption('claude:sam');
		await t.page.locator('[data-probe="ld-comp:ubuntu"]').check();
		await t.page.evaluate((secret) => {
			const el = document.querySelector('[data-probe="ld-secret"]');
			el.value = secret;
			el.dispatchEvent(new Event('input', { bubbles: true }));
		}, SECRET);
		await t.check('Review stays disabled', (await t.page.locator('[data-probe="ld-review"]').getAttribute('aria-disabled')) === 'true');
		await t.page.evaluate(() => document.querySelector('[data-probe="ld-review"]')?.click());
		await t.page.waitForTimeout(250);
		if (await t.page.locator('[data-probe="ld-confirm-go"]').count()) {
			await t.page.evaluate(() => document.querySelector('[data-probe="ld-confirm-go"]')?.click());
			await t.page.waitForTimeout(250);
		}
		await t.check('no request contains the secret', secretRequests.length === 0, secretRequests.join(', '));
	},

	async 'login delivery: delivery rechecks transport immediately before sending'(t) {
		const transport = await openFixturePanel(t, true);
		const secretRequests = watchSecretRequests(t);
		await t.page.locator('[data-probe="ld-new"]').click();
		await t.page.locator('[data-probe="ld-account"]').selectOption('claude:sam');
		await fillSecret(t);
		await t.page.locator('[data-probe="ld-comp:ubuntu"]').check();
		await t.page.locator('[data-probe="ld-review"]').click();
		await t.until('the confirmation is shown', () => !!document.querySelector('[data-probe="ld-confirm"]'), null, { hard: true });
		transport.secure = false;
		transport.destructive = false;
		const checksBefore = transport.checks;
		await t.page.locator('[data-probe="ld-confirm-go"]').click();
		await t.until('the transport refusal is shown', () => /secure connection/.test(document.querySelector('[data-probe="ld-refused"]')?.textContent || ''), null, { timeout: 10000, hard: true });
		await t.check('the recheck happened', transport.checks > checksBefore, `${checksBefore} -> ${transport.checks}`);
		await t.check('no request contains the secret after the transport changed', secretRequests.length === 0, secretRequests.join(', '));
	},

	async 'login delivery: a replace sends the reviewed computers, not later edits'(t) {
		await openFixturePanel(t, true);
		const puts = await capturePuts(t);
		await t.page.locator(ROWS).first().locator('[data-probe="ld-replace"]').click();
		await fillSecret(t);
		await t.page.locator('[data-probe="ld-comp:mac"]').uncheck();
		await t.page.locator('[data-probe="ld-comp:nas1"]').uncheck();
		await t.check('only Ubuntu is reviewed', await t.page.locator('[data-probe="ld-comp:ubuntu"]').isChecked() && !(await t.page.locator('[data-probe="ld-comp:mac"]').isChecked()) && !(await t.page.locator('[data-probe="ld-comp:nas1"]').isChecked()));
		await t.page.locator('[data-probe="ld-review"]').click();
		await t.until('the replace confirmation is shown', () => !!document.querySelector('[data-probe="ld-confirm"]'), null, { hard: true });
		const text = await t.page.locator('[data-probe="ld-confirm"]').innerText();
		await t.check('the confirmation names Ubuntu', text.includes('Ubuntu (replaces 00112233)'), text);
		await t.check('the destination controls are locked', await t.page.locator('[data-probe="ld-comp:mac"]').isDisabled() && await t.page.locator('[data-probe="ld-comp:ubuntu"]').isDisabled());
		await t.page.evaluate(() => {
			document.querySelector('[data-probe="ld-comp:ubuntu"]')?.click();
			document.querySelector('[data-probe="ld-comp:mac"]')?.click();
		});
		await t.page.locator('[data-probe="ld-confirm-go"]').click();
		await t.until('the receipt is shown', () => !!document.querySelector('[data-probe="ld-outcome"]'), null, { timeout: 10000, hard: true });
		const body = JSON.parse(puts[0] || '{}');
		await t.check('the request is exactly the reviewed Ubuntu replace', puts.length === 1 && body.confirm === 'replace' && body.targets?.length === 1 && body.targets[0].computer === 'ubuntu' && body.targets[0].expect === 'sha256:0011223344556677', puts[0] || 'no put');
	},

	async 'login delivery: a delivered Claude token is used on one profile at a time'(t) {
		await openFixturePanel(t, true);
		const applied = [];
		await t.page.route((u) => ['/api/accounts/logins/delivery/apply', '/api/accounts/logins/delivery/unapply'].includes(new URL(u).pathname), async (route) => {
			applied.push(`${new URL(route.request().url()).pathname} ${route.request().postData() || ''}`);
			await route.fulfill({ json: { loginId: '0a1b2c3d', fingerprint: 'sha256:0011223344556677', results: [{ computer: 'ubuntu:party', state: 'applied', text: 'Applied' }] } });
		});
		const uses = t.page.locator('[data-probe="ld-uses:0a1b2c3d"]');
		await t.check('with no account marked never deliver, the never-deliver control is still shown', await t.page.locator('[data-probe="ld-never"]').count() === 1 && await t.page.locator('[data-probe="ld-never-mark"]').count() === 1);
		await t.check('only the Claude tokens list profiles, not the API key', await t.page.locator('[data-probe^="ld-uses:"]').count() === 2 && await uses.count() === 1 && await t.page.locator('[data-probe="ld-uses:2c3d4e5f"]').count() === 0);
		await t.check('a differing token offers no Use', await t.page.locator('[data-probe="ld-uses:1b2c3d4e"] button').count() === 0);
		const line = await uses.innerText();
		await t.check('each profile reads in words', /Mac/.test(line) && /default uses it/.test(line) && /work uses another token/.test(line) && /Ubuntu/.test(line) && /party not using it/.test(line), line);
		await t.check('a computer not read at the last check lists no profile', await t.page.locator('[data-probe="ld-use-comp:nas1"]').count() === 0);
		await t.check('a profile on another token offers nothing to press', await t.page.locator('[data-probe="ld-use:mac:work"] button').count() === 0);
		await t.check('a profile using it offers Stop only', await t.page.locator('[data-probe="ld-use:mac:default:unapply"]').count() === 1 && await t.page.locator('[data-probe="ld-use:mac:default:apply"]').count() === 0);
		await t.page.locator('[data-probe="ld-use:ubuntu:party:apply"]').click();
		await t.until('the use confirmation is shown', () => !!document.querySelector('[data-probe="ld-confirm"]'), null, { hard: true });
		const text = await t.page.locator('[data-probe="ld-confirm"]').innerText();
		await t.check('the confirmation names the profile, the computer and the short fingerprint', /profile party on Ubuntu/.test(text) && text.includes('00112233') && /until it restarts/.test(text), text);
		await t.check('nothing was sent before confirming', applied.length === 0);
		await t.page.locator('[data-probe="ld-confirm-go"]').click();
		await t.until('the receipt is shown', () => !!document.querySelector('[data-probe="ld-outcome"]'), null, { timeout: 10000, hard: true });
		const [route, raw] = (applied[0] || ' {}').split(' ');
		const body = JSON.parse(raw || '{}');
		await t.check('one apply request names one profile and the fingerprint shown', applied.length === 1 && route === '/api/accounts/logins/delivery/apply' && body.loginId === '0a1b2c3d' && body.computer === 'ubuntu' && body.fingerprint === 'sha256:0011223344556677' && JSON.stringify(body.profiles) === '["party"]' && body.confirm === 'apply' && Object.keys(body).length === 5, applied[0] || 'none');
		await t.check('the receipt names the computer and the profile', /Ubuntu · party: Applied/.test(await t.page.locator('[data-probe="ld-outcome"]').innerText()));
		await t.check('no page text holds a secret', !LEAK.test(await t.page.locator('.ld').innerText()));
		await t.page.locator('.ld').scrollIntoViewIfNeeded();
		await t.crop('delivery-use-on-profiles', '.ld', 'Use on profiles at 1360: under the first token, Mac (default uses it, Stop; work uses another token, no button) and Ubuntu (party not using it, Use); after Use, the receipt line Ubuntu · party: Applied');
		await t.viewport(390, 844);
		await t.page.waitForTimeout(600);
		await noSideways(t, 'no sideways scroll at 390 with profiles listed');
		const cut = await t.page.locator('[data-probe^="ld-use:"]').evaluateAll((els) => els.filter((e) => e.getBoundingClientRect().right > innerWidth + 1).map((e) => e.textContent));
		await t.check('no profile runs past the screen at 390', cut.length === 0, cut);
	},

	async 'login delivery: a never-deliver account is fenced on the page'(t) {
		const MARKED = markNever(FIXTURE, ['claude:ops']);
		const BOTH = markNever(FIXTURE, ['claude:ops', 'claude:sam']);
		await signedInTransport(t, true);
		const view = await serveDeliveryView(t, MARKED);
		await t.app.stub('/api/accounts/registry', { providers: [], accounts: [], jobs: [], trash: [] });
		await t.app.noResets();
		const sent = [];
		await t.page.route((u) => new URL(u).pathname === '/api/accounts/logins/delivery/never-deliver', async (route) => {
			sent.push(route.request().postData() || '');
			view.current = BOTH;
			await route.fulfill({ json: { ...BOTH, generatedAt: new Date().toISOString() } });
		});
		await t.app.open({ page: 'accounts' });
		await t.until('the static logins are drawn', (n) => document.querySelectorAll(n).length > 0, ROWS, { timeout: 30000, hard: true });
		await t.until('the never-deliver line is drawn', () => !!document.querySelector('[data-probe="ld-never"]'), null, { timeout: 10000, hard: true });
		await t.check('the marked account is listed with Allow', await t.page.locator('[data-probe="ld-never-allow:claude:ops"]').count() === 1);
		const fenced = t.page.locator('[data-probe="ld-row:1b2c3d4e"]');
		await t.check('its login offers no Replace or Copy, only Remove', await fenced.locator('[data-probe="ld-replace"]').count() === 0 && await fenced.locator('[data-probe="ld-copy"]').count() === 0 && await fenced.locator('[data-probe="ld-remove"]').count() === 1);
		await t.check('another account still offers Replace', await t.page.locator('[data-probe="ld-row:0a1b2c3d"] [data-probe="ld-replace"]').count() === 1);
		await t.page.locator('[data-probe="ld-new"]').click();
		await t.check('the marked account cannot be picked for a new login', await t.page.locator('[data-probe="ld-account"] option[value="claude:ops"]').isDisabled());
		await t.page.locator('[data-probe="ld-never-pick"]').selectOption('claude:sam');
		await t.page.locator('[data-probe="ld-never-mark"]').click();
		await t.until('the never-deliver confirmation is shown', () => !!document.querySelector('[data-probe="ld-confirm"]'), null, { hard: true });
		const text = await t.page.locator('[data-probe="ld-confirm"]').innerText();
		await t.check('the confirmation names the account and what stays', text.includes('Never deliver logins for sam@alpha.example') && text.includes('Copies already delivered stay'), text);
		await t.check('nothing was sent before confirming', sent.length === 0);
		await t.page.locator('[data-probe="ld-confirm-go"]').click();
		await t.page.waitForTimeout(800);
		const body = JSON.parse(sent[0] || '{}');
		await t.check('one request marks exactly that account', sent.length === 1 && body.account === 'claude:sam' && body.neverDeliver === true && body.confirm === 'never-deliver' && Object.keys(body).length === 3, sent[0] || 'none');
		await t.until('the newly marked account is listed with Allow', () => !!document.querySelector('[data-probe="ld-never-allow:claude:sam"]'), null, { timeout: 10000, hard: true });
		const picker = await t.page.evaluate(() => {
			const select = document.querySelector('[data-probe="ld-never-pick"]');
			const button = document.querySelector('[data-probe="ld-never-mark"]');
			return { value: select?.value, shown: select?.selectedOptions[0]?.textContent, options: [...(select?.options || [])].map((o) => o.value), disabled: button?.getAttribute('aria-disabled') };
		});
		await t.check('after the change the picker shows Add an account and Never deliver is off', picker.value === '' && picker.shown === 'Add an account' && picker.disabled === 'true' && !picker.options.includes('claude:sam'), JSON.stringify(picker));
		const marked = t.page.locator('[data-probe="ld-uses:0a1b2c3d"]');
		await t.check('the newly marked token still lists its profiles', /party not using it/.test(await marked.innerText()) && /default uses it/.test(await marked.innerText()));
		await t.check('a profile using the marked token keeps Stop', await t.page.locator('[data-probe="ld-use:mac:default:unapply"]').count() === 1);
		await t.check('a profile not using the marked token offers no Use', await t.page.locator('[data-probe="ld-use:ubuntu:party"] button').count() === 0);
		await t.page.locator('.ld').scrollIntoViewIfNeeded();
		await t.crop('delivery-never-deliver', '.ld', 'Never deliver at 1360 after marking sam: the line "Never delivered:" lists ops and sam, each with Allow, then Add an account and a greyed Never deliver; the ops and sam rows offer only Remove; under the sam token Mac default keeps Stop and Ubuntu party has no Use');
	},

	async 'login delivery: an account marked never deliver while its form is open is never sent'(t) {
		await signedInTransport(t, true);
		const view = await serveDeliveryView(t, FIXTURE);
		await t.app.stub('/api/accounts/registry', { providers: [], accounts: [], jobs: [], trash: [] });
		await t.app.noResets();
		const puts = await capturePuts(t);
		const secretRequests = watchSecretRequests(t);
		await t.app.open({ page: 'accounts' });
		await t.until('the static logins are drawn', (n) => document.querySelectorAll(n).length > 0, ROWS, { timeout: 30000, hard: true });
		await t.page.locator('[data-probe="ld-new"]').click();
		await t.page.locator('[data-probe="ld-account"]').selectOption('claude:sam');
		await fillSecret(t);
		await t.page.locator('[data-probe="ld-comp:ubuntu"]').check();
		await t.page.locator('[data-probe="ld-review"]').click();
		await t.until('the confirmation is shown', () => !!document.querySelector('[data-probe="ld-confirm"]'), null, { hard: true });
		view.current = markNever(FIXTURE, ['claude:sam']);
		const readsBefore = view.reads;
		await t.page.locator('a[href="/app/home"]:visible').first().click();
		await t.until('Home is shown', () => location.pathname === '/app/home', null, { timeout: 10000, hard: true });
		await t.page.locator('a[href="/app/accounts"]:visible').first().click();
		await t.until('the panel reads the mark made elsewhere', () => !!document.querySelector('[data-probe="ld-never-allow:claude:sam"]'), null, { timeout: 10000, hard: true });
		await t.check('the view was read again on returning to Accounts', view.reads > readsBefore, `${readsBefore} -> ${view.reads}`);
		await t.check('the confirmation reviewed before the mark is still open', await t.page.locator('[data-probe="ld-confirm"]').count() === 1);
		await t.page.locator('[data-probe="ld-confirm-go"]').click();
		await t.page.waitForTimeout(800);
		await t.check('nothing is delivered for the marked account', puts.length === 0 && secretRequests.length === 0, JSON.stringify({ puts: puts.length, secret: secretRequests }));
		const refused = await t.page.locator('[data-probe="ld-refused"]').allInnerTexts();
		await t.check('the page says the account is now marked and nothing was sent', refused.length === 1 && refused[0] === 'This account is now marked never deliver. Nothing was sent.', JSON.stringify(refused));
		const form = await t.page.evaluate(() => {
			const select = document.querySelector('[data-probe="ld-account"]');
			return { open: !!document.querySelector('.ld-form'), value: select?.value, shown: select?.selectedOptions[0]?.textContent, review: document.querySelector('[data-probe="ld-review"]')?.getAttribute('aria-disabled') };
		});
		await t.check('the open form forgets the marked account and Review stays off', form.open && form.value === '' && form.shown === 'Pick an account' && form.review === 'true', JSON.stringify(form));
		await t.page.locator('.ld').scrollIntoViewIfNeeded();
		await t.crop('delivery-marked-while-open', '.ld', 'At 1360: the red line This account is now marked never deliver. Nothing was sent; the open form shows Pick an account with Review greyed; Never delivered: sam with Allow');
		await t.viewport(390, 844);
		await t.page.waitForTimeout(600);
		await noSideways(t, 'no sideways scroll at 390 with the refusal and the open form');
		const spill = await t.page.evaluate(() => [...document.querySelectorAll('[data-probe="ld-refused"], [data-probe="ld-never"] > *, .ld-form .field, .ld-form .ld-acts')]
			.filter((el) => { const r = el.getBoundingClientRect(); return r.left < -1 || r.right > innerWidth + 1; })
			.map((el) => el.textContent.trim().slice(0, 40)));
		await t.check('the refusal, the never-delivered line and the form fit at 390', spill.length === 0, JSON.stringify(spill));
	},

	async 'login delivery: a fixed protected account shows Always from the server flag and offers no Allow'(t) {
		const FIXED = {
			...FIXTURE,
			accounts: FIXTURE.accounts.map((a) => {
				if (a.id === 'claude:ops') return { ...a, neverDeliver: true, neverDeliverFixed: true };
				if (a.id === 'zai:1') return { ...a, neverDeliver: false, neverDeliverFixed: true };
				if (a.id === 'claude:sam') return { ...a, neverDeliver: true, neverDeliverFixed: false };
				return a;
			}),
		};
		await signedInTransport(t, true);
		await serveDeliveryView(t, FIXED);
		await t.app.stub('/api/accounts/registry', { providers: [], accounts: [], jobs: [], trash: [] });
		await t.app.noResets();
		await t.app.open({ page: 'accounts' });
		await t.until('the static logins are drawn', (n) => document.querySelectorAll(n).length > 0, ROWS, { timeout: 30000, hard: true });
		await t.until('the fixed account shows Always', () => !!document.querySelector('[data-probe="ld-never-fixed:claude:ops"]'), null, { timeout: 10000, hard: true });
		await t.check('fixed accounts show Always and never offer Allow', await t.page.locator('[data-probe="ld-never-fixed:claude:ops"]').innerText() === 'Always' && await t.page.locator('[data-probe="ld-never-allow:claude:ops"]').count() === 0 && await t.page.locator('[data-probe="ld-never-fixed:zai:1"]').innerText() === 'Always' && await t.page.locator('[data-probe="ld-never-allow:zai:1"]').count() === 0);
		await t.check('an ordinary never-deliver account still offers Allow and not Always', await t.page.locator('[data-probe="ld-never-allow:claude:sam"]').count() === 1 && await t.page.locator('[data-probe="ld-never-fixed:claude:sam"]').count() === 0);
		await t.check('a fixed-only row fences Replace and Copy and keeps Remove', await t.page.locator('[data-probe="ld-row:2c3d4e5f"] [data-probe="ld-replace"]').count() === 0 && await t.page.locator('[data-probe="ld-row:2c3d4e5f"] [data-probe="ld-copy"]').count() === 0 && await t.page.locator('[data-probe="ld-row:2c3d4e5f"] [data-probe="ld-remove"]').count() === 1);
		await t.page.locator('[data-probe="ld-new"]').click();
		await t.check('the fixed account cannot be picked for a new login', await t.page.locator('[data-probe="ld-account"] option[value="claude:ops"]').isDisabled());
	},

	async 'login delivery: plain non-private trusted peer stays locked when destructiveTransport is false'(t) {
		await openFixturePanel(t, true, false);
		const secretRequests = watchSecretRequests(t);
		const note = await t.page.locator('[data-probe="ld-transport"]').innerText();
		await t.check('the plain message names the secure origin', note.includes(SECURE_ORIGIN) && note.includes('nothing is sent over plain HTTP'), note);
		await t.page.locator('[data-probe="ld-new"]').click();
		await t.check('secret entry stays disabled when destructiveTransport is false', await t.page.locator('[data-probe="ld-secret"]').isDisabled());
		await t.page.locator('[data-probe="ld-account"]').selectOption('claude:sam');
		await t.page.locator('[data-probe="ld-comp:ubuntu"]').check();
		await t.page.evaluate((secret) => {
			const el = document.querySelector('[data-probe="ld-secret"]');
			el.value = secret;
			el.dispatchEvent(new Event('input', { bubbles: true }));
		}, SECRET);
		await t.check('Review stays disabled', (await t.page.locator('[data-probe="ld-review"]').getAttribute('aria-disabled')) === 'true');
		await t.page.evaluate(() => document.querySelector('[data-probe="ld-review"]')?.click());
		await t.page.waitForTimeout(250);
		await t.check('no request carries the secret', secretRequests.length === 0, secretRequests.join(', '));
	},

	async 'login delivery: a partial replace keeps the refused computer profiles and Stop'(t) {
		const PARTIAL = {
			...FIXTURE,
			computers: FIXTURE.computers.map((c) => (c.id === 'ubuntu' ? { ...c, profiles: ['work', 'party'] } : c)),
			logins: [
				{
					loginId: '0a1b2c3d',
					kind: 'claude-token',
					provider: 'claude',
					account: 'claude:sam',
					accountLabel: 'sam@alpha.example',
					fingerprint: 'sha256:8899aabbccddeeff',
					expiresAt: '2027-11-20T00:00:00Z',
					endsText: '2027-11-20',
					health: 'ok',
					holders: [
						{
							computer: 'ubuntu',
							deliveredAt: '2026-11-20T11:00:00Z',
							fingerprint: 'sha256:0011223344556677',
							state: 'differs',
							profiles: [{ name: 'work', state: 'applied' }],
						},
						{
							computer: 'nas1',
							deliveredAt: '2026-11-27T11:00:00Z',
							fingerprint: 'sha256:8899aabbccddeeff',
							state: 'ok',
							profiles: [],
						},
					],
				},
				{
					loginId: '3d4e5f60',
					kind: 'claude-token',
					provider: 'claude',
					account: 'claude:ops',
					accountLabel: 'ops.long-account-name@builders-collective.example',
					fingerprint: 'sha256:7766554433221100',
					expiresAt: '2027-11-20T00:00:00Z',
					endsText: '2027-11-20',
					health: 'ok',
					holders: [
						{
							computer: 'mac',
							deliveredAt: '2026-11-20T11:00:00Z',
							fingerprint: 'sha256:7766554433221100',
							state: 'other-end',
							profiles: [{ name: 'default', state: 'applied' }],
						},
					],
				},
				{
					loginId: '4e5f6071',
					kind: 'claude-token',
					provider: 'claude',
					account: 'claude:sam',
					accountLabel: 'sam@alpha.example',
					fingerprint: 'sha256:4455667788990011',
					expiresAt: '2027-11-20T00:00:00Z',
					endsText: '2027-11-20',
					health: 'ok',
					holders: [
						{
							computer: 'ubuntu',
							deliveredAt: '2026-11-20T11:00:00Z',
							fingerprint: 'sha256:4455667788990011',
							state: 'backup-only',
							profiles: [{ name: 'work', state: 'applied' }],
						},
					],
				},
				{
					loginId: '5f607182',
					kind: 'claude-token',
					provider: 'claude',
					account: 'claude:sam',
					accountLabel: 'sam@alpha.example',
					fingerprint: 'sha256:bbbbccccddddeeee',
					expiresAt: '2027-11-20T00:00:00Z',
					endsText: '2027-11-20',
					health: 'ok',
					holders: [
						{
							computer: 'ubuntu',
							deliveredAt: '2026-11-18T11:00:00Z',
							fingerprint: 'sha256:aaaabbbbccccdddd',
							state: 'backup-only',
							profiles: [{ name: 'work', state: 'applied' }],
						},
						{
							computer: 'nas1',
							deliveredAt: '2026-11-27T11:00:00Z',
							fingerprint: 'sha256:bbbbccccddddeeee',
							state: 'ok',
							profiles: [],
						},
					],
				},
			],
		};
		await signedInTransport(t, true);
		await serveDeliveryView(t, PARTIAL);
		await t.app.stub('/api/accounts/registry', { providers: [], accounts: [], jobs: [], trash: [] });
		await t.app.noResets();
		const unapplied = [];
		await t.page.route((u) => new URL(u).pathname === '/api/accounts/logins/delivery/unapply', async (route) => {
			unapplied.push(route.request().postData() || '');
			await route.fulfill({ json: { loginId: '0a1b2c3d', fingerprint: 'sha256:8899aabbccddeeff', results: [{ computer: 'ubuntu:work', state: 'unapplied', text: 'Stopped' }] } });
		});
		await t.app.open({ page: 'accounts' });
		await t.until('the partial replace rows are drawn', (n) => document.querySelectorAll(n).length === 4, ROWS, { timeout: 30000, hard: true });
		const differsUses = t.page.locator('[data-probe="ld-uses:0a1b2c3d"]');
		await t.check('the refused differs computer keeps its profile list', await differsUses.locator('[data-probe="ld-use-comp:ubuntu"]').count() === 1);
		await t.check('the applied profile on the differs computer offers Stop', await differsUses.locator('[data-probe="ld-use:ubuntu:work:unapply"]').count() === 1);
		const differsPartyText = (await differsUses.locator('[data-probe="ld-use:ubuntu:party"]').innerText()).trim();
		await t.check('a non-applied profile on the differs computer says replace first and offers no Use', differsPartyText === 'party not using it (replace first)' && await differsUses.locator('[data-probe="ld-use:ubuntu:party"] button').count() === 0, differsPartyText);
		const okDefaultText = (await differsUses.locator('[data-probe="ld-use:nas1:default"]').innerText()).trim();
		await t.check('the ok computer still says not using it and offers Use', okDefaultText.includes('default not using it') && !okDefaultText.includes('replace first') && await differsUses.locator('[data-probe="ld-use:nas1:default:apply"]').count() === 1, okDefaultText);
		const otherEndUses = t.page.locator('[data-probe="ld-uses:3d4e5f60"]');
		const otherEndWorkText = (await otherEndUses.locator('[data-probe="ld-use:mac:work"]').innerText()).trim();
		await t.check('an other-end holder keeps Stop for applied, says replace first on non-applied and offers no Use', await otherEndUses.locator('[data-probe="ld-use:mac:default:unapply"]').count() === 1 && otherEndWorkText === 'work not using it (replace first)' && await otherEndUses.locator('[data-probe="ld-use:mac:work"] button').count() === 0, otherEndWorkText);
		const backupOnlyUses = t.page.locator('[data-probe="ld-uses:4e5f6071"]');
		const backupOnlyPartyText = (await backupOnlyUses.locator('[data-probe="ld-use:ubuntu:party"]').innerText()).trim();
		await t.check('a backup-only holder keeps Stop for applied, says replace first on non-applied and offers no Use', await backupOnlyUses.locator('[data-probe="ld-use-comp:ubuntu"]').count() === 1 && await backupOnlyUses.locator('[data-probe="ld-use:ubuntu:work:unapply"]').count() === 1 && backupOnlyPartyText === 'party not using it (replace first)' && await backupOnlyUses.locator('[data-probe="ld-use:ubuntu:party"] button').count() === 0, backupOnlyPartyText);
		await differsUses.locator('[data-probe="ld-use:ubuntu:work:unapply"]').click();
		await t.until('the Stop confirmation is shown', () => !!document.querySelector('[data-probe="ld-confirm"]'), null, { hard: true });
		const confirmText = await t.page.locator('[data-probe="ld-confirm"]').innerText();
		await t.check('the Stop confirmation names the holder fingerprint rather than the newer login fingerprint', /profile work on Ubuntu/.test(confirmText) && confirmText.includes('00112233') && !confirmText.includes('8899aabb'), confirmText);
		await t.page.locator('[data-probe="ld-confirm-go"]').click();
		await t.until('the Stop receipt is shown', () => !!document.querySelector('[data-probe="ld-outcome"]'), null, { timeout: 10000, hard: true });
		const body = JSON.parse(unapplied[0] || '{}');
		await t.check('unapply sends the differs holder fingerprint', unapplied.length === 1 && body.loginId === '0a1b2c3d' && body.computer === 'ubuntu' && body.fingerprint === 'sha256:0011223344556677' && JSON.stringify(body.profiles) === '["work"]' && body.confirm === 'unapply', unapplied[0] || 'none');
		const olderBackupUses = t.page.locator('[data-probe="ld-uses:5f607182"]');
		const olderBackupPartyText = (await olderBackupUses.locator('[data-probe="ld-use:ubuntu:party"]').innerText()).trim();
		await t.check('an older backup-only holder whose applied token matches the recorded fingerprint keeps Stop and says replace first on non-applied', await olderBackupUses.locator('[data-probe="ld-use:ubuntu:work:unapply"]').count() === 1 && olderBackupPartyText === 'party not using it (replace first)' && await olderBackupUses.locator('[data-probe="ld-use:ubuntu:party"] button').count() === 0, olderBackupPartyText);
		await olderBackupUses.locator('[data-probe="ld-use:ubuntu:work:unapply"]').click();
		await t.until('the older backup Stop confirmation is shown', () => !!document.querySelector('[data-probe="ld-confirm"]'), null, { hard: true });
		const backupConfirmText = await t.page.locator('[data-probe="ld-confirm"]').innerText();
		await t.check('the older backup Stop confirmation names the backup holder fingerprint', /profile work on Ubuntu/.test(backupConfirmText) && backupConfirmText.includes('aaaabbbb') && !backupConfirmText.includes('bbbbcccc'), backupConfirmText);
		await t.page.locator('[data-probe="ld-confirm-go"]').click();
		await t.until('the older backup Stop request is sent', () => !document.querySelector('[data-probe="ld-confirm"]'), null, { timeout: 10000, hard: true });
		const backupBody = JSON.parse(unapplied[1] || '{}');
		await t.check('unapply on the older backup-only holder sends the backup holder fingerprint', unapplied.length === 2 && backupBody.loginId === '5f607182' && backupBody.computer === 'ubuntu' && backupBody.fingerprint === 'sha256:aaaabbbbccccdddd' && JSON.stringify(backupBody.profiles) === '["work"]' && backupBody.confirm === 'unapply', unapplied[1] || 'none');
	},

	async 'login delivery: a release 70 response without neverDeliverFixed hides Allow'(t) {
		const LEGACY = {
			...FIXTURE,
			accounts: FIXTURE.accounts.map(({ neverDeliverFixed: _drop, ...rest }) => (
				['claude:ops', 'claude:sam'].includes(rest.id) ? { ...rest, neverDeliver: true } : rest
			)),
		};
		await signedInTransport(t, true);
		await serveDeliveryView(t, LEGACY);
		await t.app.stub('/api/accounts/registry', { providers: [], accounts: [], jobs: [], trash: [] });
		await t.app.noResets();
		await t.app.open({ page: 'accounts' });
		await t.until('the static logins are drawn', (n) => document.querySelectorAll(n).length > 0, ROWS, { timeout: 30000, hard: true });
		await t.until('the never-delivered accounts are shown', () => !!document.querySelector('[data-probe="ld-never:claude:ops"]') && !!document.querySelector('[data-probe="ld-never:claude:sam"]'), null, { timeout: 10000, hard: true });
		await t.check('missing neverDeliverFixed hides Allow and never claims Always', await t.page.locator('[data-probe="ld-never-allow:claude:ops"]').count() === 0 && await t.page.locator('[data-probe="ld-never-allow:claude:sam"]').count() === 0 && await t.page.locator('[data-probe="ld-never-fixed:claude:ops"]').count() === 0 && await t.page.locator('[data-probe="ld-never-fixed:claude:sam"]').count() === 0);
	},

	async 'login delivery: the never-delivered line renders before the first static login'(t) {
		const EMPTY_MARKED = {
			...FIXTURE,
			accounts: FIXTURE.accounts.map((a) => (a.id === 'claude:ops' ? { ...a, neverDeliver: true, neverDeliverFixed: true } : a)),
			logins: [],
		};
		const EMPTY_BOTH = markNever(EMPTY_MARKED, ['claude:sam']);
		await signedInTransport(t, true);
		const view = await serveDeliveryView(t, EMPTY_MARKED);
		await t.app.stub('/api/accounts/registry', { providers: [], accounts: [], jobs: [], trash: [] });
		await t.app.noResets();
		const sent = [];
		await t.page.route((u) => new URL(u).pathname === '/api/accounts/logins/delivery/never-deliver', async (route) => {
			sent.push(route.request().postData() || '');
			view.current = EMPTY_BOTH;
			await route.fulfill({ json: { ...EMPTY_BOTH, generatedAt: new Date().toISOString() } });
		});
		await t.app.open({ page: 'accounts' });
		await t.until('the empty static-logins message is drawn', () => !!document.querySelector('[data-probe="ld-empty"]'), null, { timeout: 30000, hard: true });
		await t.check('the never-delivered line renders with zero logins', await t.page.locator('[data-probe="ld-never"]').count() === 1);
		await t.check('a fixed protected account shows Always with no Allow before any login exists', await t.page.locator('[data-probe="ld-never:claude:ops"]').count() === 1 && await t.page.locator('[data-probe="ld-never-fixed:claude:ops"]').innerText() === 'Always' && await t.page.locator('[data-probe="ld-never-allow:claude:ops"]').count() === 0);
		await t.check('Add an account and Never deliver are offered before any login exists', await t.page.locator('[data-probe="ld-never-pick"]').count() === 1 && await t.page.locator('[data-probe="ld-never-mark"]').count() === 1);
		await t.page.locator('[data-probe="ld-never-pick"]').selectOption('claude:sam');
		await t.page.locator('[data-probe="ld-never-mark"]').click();
		await t.until('the never-deliver confirmation is shown', () => !!document.querySelector('[data-probe="ld-confirm"]'), null, { hard: true });
		await t.page.locator('[data-probe="ld-confirm-go"]').click();
		await t.until('the newly marked account renders while still empty', () => !!document.querySelector('[data-probe="ld-never-allow:claude:sam"]') && !!document.querySelector('[data-probe="ld-empty"]'), null, { timeout: 10000, hard: true });
		await t.check('one never-deliver request was sent', sent.length === 1);
		await noSideways(t, 'no sideways scroll at 1360 with zero logins');
		await t.viewport(390, 844);
		await t.page.waitForTimeout(600);
		await noSideways(t, 'no sideways scroll at 390 with zero logins');
	},

	async 'login delivery: the never line keeps its label with a long fixed account and fits the Logins plate on phones'(t) {
		const LONG_FIXED = {
			...FIXTURE,
			accounts: FIXTURE.accounts.map((a) => (a.id === 'claude:ops' ? { ...a, neverDeliver: true, neverDeliverFixed: true } : a)),
			logins: [],
		};
		for (const pose of NEVER_POSES) {
			await t.step(pose.name, async () => {
				await t.newContext({ viewport: pose.viewport, ...(pose.screen ? { screen: pose.screen } : {}), isMobile: true, hasTouch: true, deviceScaleFactor: 1, serviceWorkers: 'block' });
				await t.app.signIn();
				await t.page.route((u) => new URL(u).pathname === '/api/auth/check', async (route) => {
					if (route.request().method() !== 'GET') return route.continue();
					await route.fulfill({ json: authCheck(true) });
				});
				await serveDeliveryView(t, LONG_FIXED);
				await t.app.stub('/api/accounts/registry', { providers: [], accounts: [], jobs: [], trash: [] });
				await t.app.noResets();
				await t.app.open({ page: 'accounts' });
				await t.until('the never line is drawn', () => !!document.querySelector('.route:not([hidden]) .lg-plate [data-probe="ld-never-fixed:claude:ops"]'), null, { timeout: 45000, hard: true });
				await t.page.evaluate(() => document.querySelector('.route:not([hidden]) [data-probe="ld-never"]').scrollIntoView({ block: 'center' }));
				await t.page.waitForTimeout(400);
				const m = await t.page.evaluate(measureNeverLine);
				await t.check(`${pose.name}: the Logins plate does not scroll sideways inside itself`, !m.missing && m.plateScroll <= 1, JSON.stringify(m));
				await t.check(`${pose.name}: every never-line item ends inside the Logins plate`, !m.missing && m.past.length === 0, JSON.stringify(m));
				await t.check(`${pose.name}: the page does not scroll sideways`, !m.missing && m.docScroll <= 1, JSON.stringify(m));
				await t.check(`${pose.name}: "Never delivered:" starts the same line as the first account`, m.labelTop !== null && m.firstLineTop !== null && Math.abs(m.labelTop - m.firstLineTop) <= 4, JSON.stringify(m));
				await t.crop(`L2-never-line-${pose.name}`, '.route:not([hidden]) [data-probe="ld-never"]', `At ${pose.name} px: "Never delivered:" and ops.long-account-name@builders-collective.example share the first line, the address wraps inside the Logins plate, Always follows it, then Add an account and Never deliver fit the plate. Synthetic data only.`);
			});
		}
	},
};
