// The Details sheet's backdrop (AF resets-sheet-overlay, MASTER-LIST row 31): at the phone width the sheet is a
// bottom sheet and the page shows above it, so the scrim must dim that page enough that no text reads through it.
// The reported pose is 402x874 with the Settings card behind the sheet. Both themes are asserted; a screenshot is
// saved for review. Synthetic accounts only, answered in the page.
import { dashboard } from '../accounts-fixture.mjs';

const EMPTY_REGISTRY = { providers: [], accounts: [], jobs: [], trash: [] };
const POSE = { width: 402, height: 874 };
// The scrim must be at least this opaque over the page. The light theme shipped at 36% (--sheet-scrim #15202B5C),
// which left the Settings text faintly readable behind the sheet; 55% is the floor this check holds.
const MIN_ALPHA = 0.55;

/** The scrim's own paint and coverage, and whether the sheet leaves any of the page showing above it. */
async function scrimFacts(t) {
	return t.page.evaluate(() => {
		const scrim = document.querySelector('.details-scrim');
		const sheet = document.querySelector('.details');
		if (!scrim || !sheet) return null;
		const paint = getComputedStyle(scrim).backgroundColor;
		const m = /^rgba?\(([^)]+)\)$/.exec(paint);
		const parts = m ? m[1].split(',').map((p) => Number(p.trim())) : [];
		const r = scrim.getBoundingClientRect();
		return {
			paint,
			alpha: parts.length === 4 ? parts[3] : 1,
			covers: r.left <= 0 && r.top <= 0 && r.right >= innerWidth && r.bottom >= innerHeight,
			sheetTop: sheet.getBoundingClientRect().top,
			viewport: [innerWidth, innerHeight],
		};
	});
}

async function openSettingsBehind(t) {
	await t.page.evaluate(() => {
		const card = document.querySelector('[data-probe="settings-card"]');
		if (!card) throw new Error('no Settings card');
		card.scrollIntoView({ block: 'center' });
	});
	await t.page.waitForTimeout(150);
}

export const tests = {
	async 'the Details sheet dims the page behind it at 402x874'(t) {
		await t.newContext({ viewport: POSE, deviceScaleFactor: 1, isMobile: true, hasTouch: true });
		await t.app.stub('/api/accounts/dashboard', dashboard());
		await t.app.stub('/api/accounts/registry', EMPTY_REGISTRY);
		await t.app.noResets();
		await t.app.open({ page: 'accounts' });
		await t.until(
			'the Accounts page is drawn from the dashboard',
			() => document.querySelectorAll('.route:not([hidden]) .acc-item[data-row]').length >= 3,
			null,
			{ timeout: 45000, hard: true },
		);

		const row = await t.page.evaluate(() =>
			document.querySelector('.route:not([hidden]) .acc-item[data-row]')?.getAttribute('data-row'));
		if (!row) throw new Error('no account row');
		await t.page.click(`.route:not([hidden]) .acc-item[data-row="${row}"] .acc-email`);
		await t.page.waitForSelector('.details', { timeout: 10000 });
		await t.page.waitForTimeout(250);

		for (const theme of ['light', 'dark']) {
			await t.page.evaluate((mode) => document.documentElement.setAttribute('data-theme', mode), theme);
			await openSettingsBehind(t);
			const facts = await scrimFacts(t);
			if (!facts) throw new Error(`${theme}: no scrim or sheet`);
			// The pose must be able to show the page behind the sheet, or this check proves nothing.
			await t.check(`${theme}: the sheet is a bottom sheet with page above it`, facts.sheetTop > 24, JSON.stringify(facts));
			await t.check(`${theme}: the scrim covers the viewport`, facts.covers, JSON.stringify(facts));
			await t.check(`${theme}: the scrim dims the page at least ${MIN_ALPHA}`, facts.alpha >= MIN_ALPHA, JSON.stringify(facts));
			await t.snap(`sheet-scrim-402-${theme}`);
		}
		await t.page.evaluate(() => document.documentElement.removeAttribute('data-theme'));
	},
};
