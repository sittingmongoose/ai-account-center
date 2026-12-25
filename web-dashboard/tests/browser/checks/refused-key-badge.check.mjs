const NOW = Date.parse('2026-12-25T10:00:00Z');
const at = (hours) => new Date(NOW + hours * 3600_000).toISOString().replace(/\.\d{3}Z$/, 'Z');
const quota = (key, label, used, minutes) => ({
	key, label, usedPercent: used, remainingPercent: 100 - used, resetAt: at(2), windowMinutes: minutes,
});
const account = (id, source, badge) => ({
	id, provider: 'opencode-go', providerLabel: 'OpenCode Go', label: `Key ${id.slice(-8)}`, email: null, plan: 'go',
	platform: 'ubuntu', host: 'ubuntu', source, status: 'needs_sign_in', ...(badge ? { badge } : {}),
	message: badge
		? 'The provider no longer accepts the key saved in OpenCode; replace it there.'
		: 'Sign in again on the configured source to refresh usage.',
	fetchedAt: at(-0.1), sampledAt: at(-0.1), isActive: false, hidden: false, trayHidden: false,
	windows: [quota('monthly', 'Monthly usage', 42, 43200)], capabilities: {}, signInNeeded: [],
});
const cursor = (id, badge) => ({
	id, provider: 'cursor', providerLabel: 'Cursor', label: 'Cursor', email: null, plan: null,
	platform: 'linux', source: 'Cursor API key', status: 'needs_sign_in', ...(badge ? { badge } : {}),
	message: badge
		? 'The provider no longer accepts the Cursor key; run cursor-key set to replace it.'
		: 'Sign in again on the configured source to refresh usage.',
	fetchedAt: at(-0.1), sampledAt: null, isActive: false, hidden: false, trayHidden: false,
	windows: [], capabilities: {}, signInNeeded: [],
});

const FIXTURE = {
	schemaVersion: 1,
	updatedAt: at(-0.02),
	accounts: [
		account('opencode-go:keyrefused', 'The key saved in OpenCode', 'New key needed'),
		account('opencode-go:signedout', 'Account on Ubuntu', null),
	],
};

const CURSOR_FIXTURE = {
	schemaVersion: 1,
	updatedAt: at(-0.02),
	accounts: [
		cursor('cursor:keyrefused', 'New key needed'),
		cursor('cursor:signedout', null),
	],
};

const words = (t) => t.page.evaluate(() => Object.fromEntries([...document.querySelectorAll('.route:not([hidden]) .acc-item[data-row]')]
	.map((row) => [row.getAttribute('data-row'), row.querySelector('.acc-status')?.textContent?.trim() ?? ''])));

async function openAccounts(t, fixture) {
	await t.app.stub('/api/accounts/dashboard', fixture);
	await t.app.stub('/api/accounts/registry', { providers: [], accounts: [], jobs: [], trash: [] });
	await t.app.noResets();
	await t.app.open({ page: 'accounts' });
	await t.until('both rows are drawn', () => document.querySelectorAll('.route:not([hidden]) .acc-item[data-row]').length === 2, null, { timeout: 45000, hard: true });
}

async function badgeAt(t, width, height, mobile) {
	await t.newContext({ viewport: { width, height }, deviceScaleFactor: 1, ...(mobile ? { isMobile: true, hasTouch: true } : {}) });
	await t.viewport(width, height);
	await openAccounts(t, FIXTURE);
	await t.page.waitForTimeout(1500);
	const drawn = await words(t);
	await t.check(`the refused key's row says New key needed at ${width}px`, drawn['opencode-go:keyrefused'] === 'New key needed', JSON.stringify(drawn));
	await t.check(`a real sign-in's row keeps Sign-in needed at ${width}px`, drawn['opencode-go:signedout'] === 'Sign-in needed', JSON.stringify(drawn));
	await t.check(`no sideways scroll at ${width}px`, await t.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1));
	await t.page.evaluate(() => document.querySelector('[data-row="opencode-go:keyrefused"]')?.scrollIntoView({ block: 'center' }));
	await t.page.waitForTimeout(400);
	await t.shot(`refused-key-badge-${width}`,
		`The OpenCode key row badges "New key needed" over "The provider no longer accepts the key saved in OpenCode; replace it there."; the signed-out row above it keeps "Sign-in needed" at ${width}px`);
}

async function cursorBadgeAt(t, width, height, mobile) {
	await t.newContext({ viewport: { width, height }, deviceScaleFactor: 1, ...(mobile ? { isMobile: true, hasTouch: true } : {}) });
	await t.viewport(width, height);
	await openAccounts(t, CURSOR_FIXTURE);
	await t.page.waitForTimeout(1500);
	const drawn = await words(t);
	await t.check(`the refused Cursor key says New key needed at ${width}px`, drawn['cursor:keyrefused'] === 'New key needed', JSON.stringify(drawn));
	await t.check(`a Cursor account with no key keeps Sign-in needed at ${width}px`, drawn['cursor:signedout'] === 'Sign-in needed', JSON.stringify(drawn));
	const buttons = await t.page.evaluate(() => [...document.querySelectorAll('.route:not([hidden]) section[data-provider="cursor"] button')]
		.map((button) => button.textContent.trim()));
	await t.check(`the refused Cursor key's card offers replacing the key, not signing in at ${width}px`,
		buttons.includes('Replace key') && !buttons.includes('Sign in'), JSON.stringify(buttons));
	const how = await t.page.evaluate(() => document.querySelector('.route:not([hidden]) section[data-provider="cursor"] .pf-how')?.textContent?.trim() ?? '');
	await t.check(`the refused Cursor key's card names the command where a phone can read it at ${width}px`,
		how.includes('dashboard cursor-key set'), how);
	await t.check(`no sideways scroll at ${width}px`, await t.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1));
	await t.page.evaluate(() => document.querySelector('[data-row="cursor:keyrefused"]')?.scrollIntoView({ block: 'center' }));
	await t.page.waitForTimeout(400);
	await t.shot(`refused-cursor-key-${width}`,
		`The Cursor account's refused key badges "New key needed" over "The provider no longer accepts the Cursor key; run cursor-key set to replace it.", and the card's foot names the dashboard command; a Cursor account with no key keeps "Sign-in needed" at ${width}px`);
}

export const tests = {
	'accounts: a refused key badges New key needed at 1600': (t) => badgeAt(t, 1600, 900, false),
	'accounts: a refused key badges New key needed at 393': (t) => badgeAt(t, 393, 900, true),
	'accounts: a refused Cursor key badges New key needed at 1440': (t) => cursorBadgeAt(t, 1440, 900, false),
	'accounts: a refused Cursor key badges New key needed at 393': (t) => cursorBadgeAt(t, 393, 900, true),
};
