import { dashboard } from '../accounts-fixture.mjs';

const withHome = (kind) => {
	const fixture = dashboard({ loginsStep3: true });
	const row = fixture.accounts.find((account) => account.id === 'codex:one');
	row.otherHome = { key: 'a'.repeat(64), kind };
	return fixture;
};

const rowOf = async (t, id) => t.page.evaluate((wanted) => {
	const item = document.querySelector(`.route:not([hidden]) .acc-item[data-row="${wanted}"]`);
	if (!item) return null;
	const text = item.querySelector('.row-line .rl-text');
	const button = item.querySelector('.row-line .rl-acts button');
	const box = (element) => element ? element.getBoundingClientRect().toJSON() : null;
	return {
		line: text ? text.textContent.trim() : '',
		label: button ? button.textContent.trim() : '',
		probe: button ? button.getAttribute('data-probe') || '' : '',
		status: item.querySelector('.acc-state, .acc-status, .acc-badge')?.textContent.trim() || '',
		line_box: box(item.querySelector('.row-line')),
		button_box: box(button),
		item_box: box(item),
	};
}, id);

const load = async (t, width, height, kind) => {
	await t.newContext({ viewport: { width, height }, deviceScaleFactor: 1, serviceWorkers: 'block' });
	await t.app.stub('/api/accounts/dashboard', withHome(kind));
	await t.app.stub('/api/accounts/registry', { providers: [], accounts: [], jobs: [], trash: [] });
	await t.app.noResets();
	await t.viewport(width, height);
	await t.app.open({ page: 'accounts' });
	await t.until('the Codex row is on the Accounts page', () => !!document.querySelector('.route:not([hidden]) .acc-item[data-row="codex:one"]'), null, { timeout: 30000 });
};

const noSideways = async (t, name) => t.check(name, await t.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1));

export const tests = {
	async 'the second Codex home that is signed out, at 1600 and 393'(t) {
		await load(t, 1600, 1000, 'terminal');
		await t.step('the line names the terminal and offers its own button', async () => {
			const row = await rowOf(t, 'codex:one');
			if (row.line !== "The terminal's Codex on Ubuntu VM is signed out.") {
				throw new Error(`the line reads ${JSON.stringify(row.line)}`);
			}
			if (row.label !== 'Sign in there' || !row.probe.startsWith('signin-there:codex:one')) {
				throw new Error(`the button reads ${JSON.stringify([row.label, row.probe])}`);
			}
		});
		await t.step('the row itself still reads well', async () => {
			const row = await rowOf(t, 'codex:one');
			if (row.status !== 'OK' && row.status !== '') {
				throw new Error(`the row's word is ${JSON.stringify(row.status)}`);
			}
		});
		await t.shot('codex-other-home-1600',
			'One Codex row reads "The terminal\'s Codex on Ubuntu VM is signed out." with "Sign in there" at the end of that line; the row above it keeps its own status and actions');
		await noSideways(t, 'no sideways scroll with the second-home line at 1600');
		await t.viewport(393, 860);
		await t.until('the line is still shown at 393', () => !!document.querySelector('.route:not([hidden]) .acc-item[data-row="codex:one"] .row-line .rl-acts button'), null, { timeout: 10000 });
		await t.step('at 393 the button sits inside the line, on it or right below', async () => {
			const row = await rowOf(t, 'codex:one');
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
		await load(t, 1600, 1000, 't3');
		const row = await rowOf(t, 'codex:one');
		await t.check('the line names T3, not the terminal', row.line === "T3's Codex on Ubuntu VM is signed out.");
	},
};
