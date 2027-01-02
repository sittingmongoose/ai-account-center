const ago = (minutes) => new Date(Date.now() - minutes * 60_000).toISOString();
const KEPT_AT = ago(149);
const LIVE_AT = ago(5);
const KEPT = 'sampled 2h 29m ago';
const ANSWERED = 'The provider answered 503; the last reading is kept';

const account = (id, provider, email, extra = {}) => ({
	id, provider, providerLabel: provider, label: email, email, plan: null,
	platform: 'ubuntu', host: 'ubuntu', source: `${provider} on Ubuntu`, status: 'cached', message: null,
	fetchedAt: null, sampledAt: null, isActive: false, hidden: false, trayHidden: false,
	windows: [], capabilities: {}, signInNeeded: [], ...extra,
});

const DASHBOARD = {
	schemaVersion: 1,
	updatedAt: ago(1),
	accounts: [
		account('kept-claude-words', 'claude', 'home@example.test', { message: ANSWERED, sampledAt: KEPT_AT }),
		account('kept-claude-quiet', 'claude', 'work@example.test', { sampledAt: KEPT_AT }),
		account('live-claude', 'claude', 'example@example.test', { status: 'ok', sampledAt: LIVE_AT }),
		account('kept-codex', 'codex', 'home@example.test', { sampledAt: KEPT_AT }),
		account('kept-qwen', 'qwen', 'work@example.test', { sampledAt: KEPT_AT }),
	],
	settings: {
		refreshIntervalSeconds: 60, visibilityAvailable: true,
		hiddenProviders: [], hiddenAccountIds: [], trayHiddenProviders: [], trayHiddenAccountIds: [],
	},
};

const EMPTY_REGISTRY = { providers: [], accounts: [], jobs: [], trash: [] };

const stateOf = (t, id) => t.page.evaluate((row) => {
	const item = document.querySelector(`.route:not([hidden]) .acc-item[data-row="${row}"]`);
	if (!item) return { missing: true };
	const text = (selector) => item.querySelector(selector)?.textContent ?? null;
	return {
		word: text('.acc-status'),
		age: text('.acc-sampled'),
		reason: text('.acc-why'),
		state: item.querySelector('.acc-state')?.textContent ?? null,
	};
}, id);

const noSideways = async (t, name) =>
	t.check(name, await t.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1));

export const tests = {
	async 'accounts: a kept reading says why it is not fresh behind its age'(t) {
		await t.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1, serviceWorkers: 'block', timezoneId: 'UTC' });
		await t.app.stub('/api/accounts/dashboard', DASHBOARD);
		await t.app.stub('/api/accounts/registry', EMPTY_REGISTRY);
		await t.app.noResets();
		await t.app.open({ page: 'accounts' });
		await t.until('every account row is drawn', (count) => document.querySelectorAll('.route:not([hidden]) .acc-item[data-row]').length === count, DASHBOARD.accounts.length, { timeout: 45000, hard: true });

		const answered = await stateOf(t, 'kept-claude-words');
		await t.check('the age stays under its own word', answered.word === 'Stale' && answered.age === KEPT, JSON.stringify(answered));
		await t.check('the account\'s own sentence stands behind the age, without its final stop', answered.reason === ANSWERED, JSON.stringify(answered));
		await t.check('no ". ·" stands before the source', !(answered.state ?? '').includes('. ·') && !(answered.state ?? '').endsWith('.'), JSON.stringify(answered));
		const quiet = await stateOf(t, 'kept-claude-quiet');
		await t.check('a kept reading with nothing of its own keeps the age alone', quiet.reason === null && quiet.age === KEPT, JSON.stringify(quiet));
		const providers = {
			claude: quiet.reason,
			codex: (await stateOf(t, 'kept-codex')).reason,
			qwen: (await stateOf(t, 'kept-qwen')).reason,
		};
		await t.check('every provider keeps the age alone when it has no words of its own', Object.values(providers).every((reason) => reason === null), JSON.stringify(providers));
		const liveRow = await stateOf(t, 'live-claude');
		await t.check('a live reading keeps the age alone', liveRow.age === 'sampled 5m ago' && liveRow.reason === null, JSON.stringify(liveRow));
		await noSideways(t, 'no sideways scroll at 1440');

		await t.page.locator('.route:not([hidden]) .prov[data-provider="claude"]').scrollIntoViewIfNeeded();
		await t.crop('kept-reason-1440', '.route:not([hidden]) .prov[data-provider="claude"]', 'Accounts at 1440: a kept reading shows when it was sampled and, behind that age, only the account\'s own words, without the sentence\'s final stop; a reading with no words of its own keeps the age alone.');

		await t.viewport(390, 844);
		await t.page.waitForTimeout(600);
		const phone = await stateOf(t, 'kept-codex');
		await t.check('a reading with nothing of its own keeps the age alone on a phone', phone.reason === null && phone.age === KEPT, JSON.stringify(phone));
		const phoneAnswered = await stateOf(t, 'kept-claude-words');
		await t.check('a long reason is not cut on a phone', phoneAnswered.reason === ANSWERED, JSON.stringify(phoneAnswered));
		await noSideways(t, 'no sideways scroll at 390');
		await t.page.locator('.route:not([hidden]) .prov[data-provider="claude"]').scrollIntoViewIfNeeded();
		await t.crop('kept-reason-390', '.route:not([hidden]) .prov[data-provider="claude"]', 'Accounts at 390: the same kept readings, each age and the account\'s own words on their own lines with nothing cut.');
		await t.audit('accounts with kept readings at 390');
	},
};
