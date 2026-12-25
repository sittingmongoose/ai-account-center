import { dashboard } from '../accounts-fixture.mjs';

const withHome = (kind) => {
	const fixture = dashboard({ loginsStep3: true });
	fixture.accounts.find((account) => account.id === 'codex:one').otherHome = { key: 'a'.repeat(64), kind };
	return fixture;
};

const stubDash = async (t, fixture) => {
	await t.app.stub('/api/accounts/dashboard', fixture);
	await t.app.stub('/api/accounts/registry', { providers: [], accounts: [], jobs: [], trash: [] });
	await t.app.stub('/api/auth/devices', { devices: [] });
	await t.app.noResets();
};

const openAccounts = async (t) => {
	await t.app.open({ page: 'accounts' });
	await t.until('the Codex row is on the Accounts page', () => !!document.querySelector('.route:not([hidden]) .acc-item[data-row="codex:one"]'), null, { timeout: 30000 });
};

const seen = async (t) => t.page.evaluate(() => {
	const item = document.querySelector('.route:not([hidden]) .acc-item[data-row="codex:one"]');
	const box = (element) => element ? element.getBoundingClientRect().toJSON() : null;
	const button = item.querySelector('.row-line .rl-acts button');
	const text = (selector) => item.querySelector(selector)?.textContent.trim() ?? '';
	return {
		rows: document.querySelectorAll('.route:not([hidden]) .acc-item').length,
		state: text('.acc-state'),
		meta: text('.acc-meta'),
		line: text('.row-line .rl-text'),
		label: button ? button.textContent.trim() : '',
		probe: button ? button.getAttribute('data-probe') || '' : '',
		line_box: box(item.querySelector('.row-line')),
		button_box: box(button),
		item_box: box(item),
	};
});

const noSideways = async (t, name) => t.check(name, await t.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1));

const CODE_JOB = {
	id: 'job-there', state: 'awaiting_code', kind: 'install', provider: 'codex',
	verification: { url: 'https://example.invalid/device', userCode: 'ABCD-EFGH', expiresAt: new Date(Date.now() + 15 * 60_000).toISOString() },
};

export const tests = {
	async 'the second Codex home that is signed out, at 1600 and 393'(t) {
		await t.newContext({ viewport: { width: 1600, height: 1000 }, deviceScaleFactor: 1, serviceWorkers: 'block' });
		await stubDash(t, dashboard({ loginsStep3: true }));
		await openAccounts(t);
		const without = await seen(t);
		await t.step('a Codex row with one home shows no such line', async () => {
			if (without.line !== '' || without.label !== '') {
				throw new Error(`a line appeared with no second home: ${JSON.stringify([without.line, without.label])}`);
			}
		});
		await stubDash(t, withHome('terminal'));
		await openAccounts(t);
		const shown = await seen(t);
		await t.step('the line names the terminal and offers its own button', async () => {
			if (shown.line !== "The terminal's Codex on Ubuntu VM is signed out.") {
				throw new Error(`the line reads ${JSON.stringify(shown.line)}`);
			}
			if (shown.label !== 'Sign in there' || !shown.probe.startsWith('signin-there:codex:one')) {
				throw new Error(`the button reads ${JSON.stringify([shown.label, shown.probe])}`);
			}
		});
		await t.step('the row keeps its own word, its meta and the count', async () => {
			if (shown.rows !== without.rows || shown.state !== without.state || shown.meta !== without.meta) {
				throw new Error(`the row changed: ${JSON.stringify([without.rows, shown.rows, without.state, shown.state, without.meta, shown.meta])}`);
			}
		});
		await t.shot('codex-other-home-1600',
			'One Codex row reads "The terminal\'s Codex on Ubuntu VM is signed out." with "Sign in there" ending that line; the row above keeps its own state, meta, badge and actions');
		await noSideways(t, 'no sideways scroll with the second-home line at 1600');
		await t.viewport(393, 860);
		await t.until('the line is still shown at 393', () => !!document.querySelector('.route:not([hidden]) .acc-item[data-row="codex:one"] .row-line .rl-acts button'), null, { timeout: 10000 });
		await t.step('at 393 the button sits inside the row, on its line or right below', async () => {
			const row = await seen(t);
			const inside = row.button_box.left >= row.item_box.left - 1 && row.button_box.right <= row.item_box.right + 1;
			if (!inside) {
				throw new Error(`the button leaves the row: ${JSON.stringify([row.button_box, row.item_box])}`);
			}
			if (row.button_box.top < row.line_box.top - 1 || row.button_box.top > row.line_box.bottom + row.button_box.height + 1) {
				throw new Error(`the button is away from its line: ${JSON.stringify([row.button_box, row.line_box])}`);
			}
		});
		await t.shot('codex-other-home-393',
			'The note wraps inside the row and "Sign in there" ends it or stands right below; no word alone on a line and no sideways scroll');
		await noSideways(t, 'no sideways scroll with the second-home line at 393');
	},

	async 'a T3 folder that is signed out names T3'(t) {
		await t.newContext({ viewport: { width: 1600, height: 1000 }, deviceScaleFactor: 1, serviceWorkers: 'block' });
		await stubDash(t, withHome('t3'));
		await openAccounts(t);
		const row = await seen(t);
		await t.check('the line names T3, not the terminal', row.line === "T3's Codex on Ubuntu VM is signed out.", `the line reads ${JSON.stringify(row.line)}`);
	},

	async 'the panel a click on Sign in there opens names which Codex'(t) {
		await t.newContext({ viewport: { width: 1600, height: 1000 }, deviceScaleFactor: 1, serviceWorkers: 'block' });
		await stubDash(t, withHome('terminal'));
		await openAccounts(t);
		await t.page.route((u) => String(u).includes('/signin-again'), (r) => r.fulfill({ json: { job: CODE_JOB } }));
		await t.page.route((u) => new URL(String(u)).pathname === '/api/accounts/signin-jobs/job-there', (r) => r.fulfill({ json: CODE_JOB }));
		await t.page.click('.route:not([hidden]) .acc-item[data-row="codex:one"] .row-line .rl-acts button');
		await t.until('the sign-in panel is open', () => !!document.querySelector('.flow .flow-body'), null, { timeout: 15000 });
		await t.step('the panel names the terminal\'s Codex on its computer', async () => {
			const body = await t.page.evaluate(() => document.querySelector('.flow .flow-body')?.textContent.trim() ?? '');
			if (!body.startsWith("This sign-in is for the terminal's Codex on Ubuntu VM. ")) {
				throw new Error(`the panel reads ${JSON.stringify(body)}`);
			}
		});
		await t.shot('codex-other-home-panel',
			'The sign-in panel opens on the Codex row and its first sentence reads "This sign-in is for the terminal\'s Codex on Ubuntu VM."');
	},
};
