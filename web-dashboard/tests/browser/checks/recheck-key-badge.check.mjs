import { readFileSync } from 'node:fs';

const ROWS = JSON.parse(readFileSync(new URL('./fixtures/key-badge-rows.json', import.meta.url), 'utf8'));
const NOW = Date.parse('2026-12-25T10:00:00Z');
const at = (hours) => new Date(NOW + hours * 3600_000).toISOString().replace(/\.\d{3}Z$/, 'Z');

const CASES = [
	{ name: 'opencode refused key', row: 'opencode refused key', login: 'refused OpenCode key', refused: true },
	{ name: 'opencode signed out', row: 'opencode signed out', login: 'OpenCode signed out', refused: false },
	{ name: 'cursor refused key', row: 'cursor refused key', login: 'refused Cursor key', refused: true },
	{ name: 'cursor signed out', row: 'cursor signed out', login: 'Cursor signed out', refused: false },
];

const loginRow = (login, provider) => {
	const row = ROWS.logins[login].row;
	const account = ROWS.logins[login].account;
	return {
		id: `${provider}:ubuntu:${account.id}`, provider, providerLabel: account.label,
		account: account.label, computer: 'Ubuntu', tool: row.kind === 'static' ? 'API key' : 'Cursor app',
		location: 'AAC logins folder', kind: row.kind, kindLabel: row.kind === 'static' ? 'API key' : 'Tool sign-in',
		endsAt: null, endsText: 'No set end', renewer: row.renewer, health: row.health,
		healthText: row.healthText, lastRenewal: '',
	};
};

async function recheck(t, kase, width, height, mobile) {
	const account = ROWS.accounts[kase.row];
	const provider = account.provider;
	const parent = account.id.split(':').slice(0, 2).join(':');
	await t.newContext({ viewport: { width, height }, deviceScaleFactor: 1, ...(mobile ? { isMobile: true, hasTouch: true } : {}) });
	await t.viewport(width, height);
	await t.app.stub('/api/accounts/dashboard', { schemaVersion: 1, updatedAt: at(-0.02), accounts: [account] });
	await t.app.stub('/api/accounts/registry', {
		providers: [], jobs: [], trash: [],
		accounts: [{ id: parent, provider, label: account.providerLabel, credential: { kind: 'discover' }, actions: { recheck: true } }],
	});
	await t.app.stub('/api/accounts/logins', {
		version: 1, generatedAt: at(-0.02), rows: [loginRow(kase.login, provider)],
		counts: { total: 1, needsYou: 1, expiring: 0 }, notes: [],
	});
	let asked = 0;
	await t.page.route(/\/api\/accounts\/[^/]+\/recheck/, (route) => {
		asked += 1;
		return route.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify({ account }) });
	});
	await t.app.noResets();
	await t.app.open({ page: 'accounts' });
	await t.until('the row is drawn', () => document.querySelectorAll('.route:not([hidden]) .acc-item[data-row]').length >= 1, null, { timeout: 45000, hard: true });
	await t.page.waitForTimeout(1500);
	const row_word = await t.page.evaluate(() => document.querySelector('.route:not([hidden]) .acc-item[data-row] .acc-status')?.textContent?.trim() ?? '');
	const login_word = await t.page.evaluate((provider) =>
		document.querySelector(`.route:not([hidden]) section[data-card="logins"] .lg-row[data-provider="${provider}"] .lg-h`)?.textContent?.trim() ?? '', provider);
	const button = t.page.locator(`.route:not([hidden]) section[data-provider="${provider}"] button`, { hasText: 'Re-check' }).first();
	let clicked = 'no Re-check button';
	if (await button.count()) {
		await button.click({ timeout: 8000 }).then(() => { clicked = 'clicked'; }, (error) => { clicked = `not clickable: ${String(error).slice(0, 80)}`; });
	}
	await t.page.waitForTimeout(1500);
	const toast = await t.page.evaluate(() => [...document.querySelectorAll('[class*="toast"]')]
		.map((element) => element.innerText.replace(/\s+/g, ' ').trim()).filter(Boolean)[0] ?? '(no toast)');
	const said = `${row_word} | logins=${login_word} | ${clicked} asked=${asked} | toast=${toast}`;
	console.log(`R2KB page | ${kase.name} at ${width} | ${said}`);
	const wanted = ROWS.logins[kase.login].row.healthText;
	if (kase.refused) {
		await t.check(`a refused key's Re-check asks for the key at ${width}px`,
			toast.includes(account.message) && toast.includes(row_word) && !toast.includes('Sign in, then re-check.'), said);
		await t.check(`a refused key's Logins row says ${row_word} at ${width}px`, login_word === wanted && row_word === 'New key needed', said);
	} else {
		await t.check(`a signed-out account's Re-check asks for the sign-in at ${width}px`,
			toast.endsWith(`${row_word}. Sign in, then re-check.`) && row_word === 'Sign-in needed', said);
		await t.check(`a signed-out account's Logins row says Sign in again at ${width}px`, login_word === wanted, said);
	}
	await t.page.waitForTimeout(200);
	await t.shot(`recheck-${kase.name.replaceAll(' ', '-')}-${width}`,
		`${kase.name} at ${width}px after Re-check: the row, the message and the Logins card`);
}

export const tests = Object.fromEntries(CASES.flatMap((kase) => [
	[`key-badge: recheck ${kase.name} at 1440`, (t) => recheck(t, kase, 1440, 900, false)],
	[`key-badge: recheck ${kase.name} at 393`, (t) => recheck(t, kase, 393, 900, true)],
]));
