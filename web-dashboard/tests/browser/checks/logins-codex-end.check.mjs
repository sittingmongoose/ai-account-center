import { readFileSync } from 'node:fs';

const ROWS = '.route:not([hidden]) .lg-plate .lg-row:not(.lg-headrow)';
const FIXTURE = JSON.parse(readFileSync(new URL('./fixtures/codex-end-rows.json', import.meta.url), 'utf8'));
const BASE = Date.parse('2027-01-10T09:00:00Z');
const DAY = 86_400_000;

const CASES = ['renewed, four days left', 'renewed, ended two days ago', 'no refresh token, four days left'];

const codexRow = (name) => {
	const kase = FIXTURE.rows[name];
	return {
		...kase.row,
		endsAt: new Date(BASE + kase.endsInDays * DAY).toISOString().replace(/\.\d{3}Z$/, 'Z'),
		lastRenewal: '',
	};
};

const loginsView = (rows) => ({
	version: 1,
	generatedAt: new Date(BASE).toISOString(),
	counts: {
		total: rows.length,
		needsYou: rows.filter((row) => row.health === 'needs_you' || row.health === 'ended').length,
		expiring: rows.filter((row) => row.health === 'expiring').length,
	},
	notes: [],
	rows,
});

const noSideways = async (t, name) =>
	t.check(name, await t.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1));

export const tests = {
	async 'logins: a Codex row shows when its login ends and that AAC renews it'(t) {
		const rows = CASES.map(codexRow);
		await t.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1, serviceWorkers: 'block', timezoneId: 'UTC' });
		await t.app.stub('/api/accounts/logins', loginsView(rows));
		await t.app.stub('/api/accounts/registry', { providers: [], accounts: [], jobs: [], trash: [] });
		await t.app.noResets();
		await t.app.open({ page: 'accounts' });
		await t.until('every Codex row is drawn', ({ rows: rows_, count }) => document.querySelectorAll(rows_).length === count, { rows: ROWS, count: rows.length }, { timeout: 30000, hard: true });
		const endings = await t.page.locator(`${ROWS} .lg-ends`).allInnerTexts();
		await t.check('the ends column names each login\'s end', endings.join('|') === rows.map((row) => row.endsText).join('|'), endings);
		const renewers = await t.page.locator(`${ROWS} .lg-renew`).allInnerTexts();
		await t.check('the renewer column names who keeps each login', renewers.join('|') === rows.map((row) => row.renewer).join('|'), renewers);
		const words = await t.page.locator(`${ROWS} .lg-h`).allInnerTexts();
		await t.check('each row says what its sign-in is doing', words.join('|') === rows.map((row) => row.healthText).join('|'), words);
		const meta = await t.page.locator('.lg-plate .plate-meta').innerText();
		await t.check('the plate counts one login that ends soon, not three', meta.includes('1 ends soon') && !meta.includes('3 end'), meta);
		await t.check('the ended login reads in the critical tone', await t.page.locator(`${ROWS} .lg-h.crit`).count() === 1);
		await t.page.locator('.lg-plate').scrollIntoViewIfNeeded();
		await t.crop('logins-codex-end-1440', '.lg-plate', 'Logins plate at 1440: a Codex login four days from its end that AAC renews reads Renews itself, the one whose end passed reads Ended in the critical tone, and only the login with no refresh token reads Ends soon; AAC or Codex itself under Renewed by.');
		await noSideways(t, 'no sideways scroll at 1440');
		await t.viewport(390, 844);
		await t.page.waitForTimeout(600);
		const phone = await t.page.locator(`${ROWS} .lg-ends`).allInnerTexts();
		await t.check('each end reads in full on a phone', phone.join('|') === endings.join('|'), phone);
		const phoneRenewers = await t.page.locator(`${ROWS} .lg-renew`).allInnerTexts();
		await t.check('each renewer reads in full on a phone', phoneRenewers.join('|') === renewers.join('|'), phoneRenewers);
		const phoneWords = await t.page.locator(`${ROWS} .lg-h`).allInnerTexts();
		await t.check('each sign-in word reads in full on a phone', phoneWords.join('|') === words.join('|'), phoneWords);
		await noSideways(t, 'no sideways scroll at 390');
		await t.page.locator('.lg-plate').scrollIntoViewIfNeeded();
		await t.crop('logins-codex-end-390', '.lg-plate', 'Logins plate at 390: the same three Codex logins, each with its end, its sign-in word and its renewer on their own lines and nothing cut.');
		await t.audit('accounts with Codex logins at 390');
	},
};
