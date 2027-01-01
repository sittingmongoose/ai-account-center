const ROWS = '.route:not([hidden]) .lg-plate .lg-row:not(.lg-headrow)';

const codexRow = (over) => ({
	id: 'codex:ubuntu:codex',
	provider: 'codex',
	providerLabel: 'Codex',
	account: 'sam@example.test',
	computer: 'Ubuntu',
	tool: 'Codex',
	location: 'Codex home',
	kind: 'tool',
	kindLabel: 'Tool sign-in',
	endsAt: null,
	endsText: '',
	renewer: 'Codex itself',
	health: 'ok',
	healthText: 'Present',
	lastRenewal: '',
	...over,
});

const loginsView = (rows) => ({
	version: 1,
	generatedAt: new Date().toISOString(),
	counts: { total: rows.length, needsYou: 0, expiring: rows.length },
	notes: [],
	rows,
});

const noSideways = async (t, name) =>
	t.check(name, await t.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1));

export const tests = {
	async 'logins: a Codex row shows when its login ends and that AAC renews it'(t) {
		const soon = codexRow({
			endsAt: '2027-01-10T09:00:00.000Z',
			endsText: 'in 4 days',
			renewer: 'AAC',
			health: 'ok',
			healthText: 'Present',
		});
		const ended = codexRow({
			id: 'codex:mac:codex',
			account: 'work@example.test',
			computer: 'Mac',
			endsAt: '2026-12-30T09:00:00.000Z',
			endsText: 'ended 2 days ago',
			renewer: 'AAC',
			health: 'ended',
			healthText: 'Ended',
		});
		await t.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1, serviceWorkers: 'block', timezoneId: 'UTC' });
		await t.app.stub('/api/accounts/logins', loginsView([soon, ended]));
		await t.app.stub('/api/accounts/registry', { providers: [], accounts: [], jobs: [], trash: [] });
		await t.app.noResets();
		await t.app.open({ page: 'accounts' });
		await t.until('both Codex rows are drawn', (n) => document.querySelectorAll(n).length === 2, ROWS, { timeout: 30000, hard: true });
		const endings = await t.page.locator(`${ROWS} .lg-ends`).allInnerTexts();
		await t.check('the ends column names each login\'s end', endings.join('|') === 'in 4 days|ended 2 days ago', endings);
		const renewers = await t.page.locator(`${ROWS} .lg-renew`).allInnerTexts();
		await t.check('the renewer column says AAC for both', renewers.length === 2 && renewers.every((word) => word === 'AAC'), renewers);
		await t.check('the ended login reads in the critical tone', await t.page.locator(`${ROWS} .lg-h.crit`).count() === 1);
		await t.page.locator('.lg-plate').scrollIntoViewIfNeeded();
		await t.crop('logins-codex-end-1440', '.lg-plate', 'Logins plate at 1440: one Codex login ending in four days and one that ended two days ago, each with its end under Ends and AAC under Renewed by; the ended one reads Ended in the critical tone.');
		await noSideways(t, 'no sideways scroll at 1440');
		await t.viewport(390, 844);
		await t.page.waitForTimeout(600);
		const phone = await t.page.locator(`${ROWS} .lg-ends`).allInnerTexts();
		await t.check('each end reads in full on a phone', phone.join('|') === endings.join('|'), phone);
		const phoneRenewers = await t.page.locator(`${ROWS} .lg-renew`).allInnerTexts();
		await t.check('each renewer reads in full on a phone', phoneRenewers.every((word) => word === 'AAC'), phoneRenewers);
		await noSideways(t, 'no sideways scroll at 390');
		await t.page.locator('.lg-plate').scrollIntoViewIfNeeded();
		await t.crop('logins-codex-end-390', '.lg-plate', 'Logins plate at 390: the same two Codex logins, each with its end and AAC on their own lines and nothing cut.');
		await t.audit('accounts with Codex logins at 390');
	},
};
