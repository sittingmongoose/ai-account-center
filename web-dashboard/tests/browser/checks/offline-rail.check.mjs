import { homeAccounts, homeProfiles } from '../home-fixture.mjs';

export const tests = {};

for (const [name, width, height, safe, mobile] of [
	['desktop', 1440, 900, '0,84,0,0', false],
	['folded phone', 466, 678, '0,84,34,0', true],
	['folded phone on its side, rail right', 678, 466, '0,84,34,0', true],
	['folded phone on its side, rail left', 678, 466, '0,0,34,84', true],
	['landscape phone', 874, 353, '0,62,21,62', true],
]) {
	tests[`offline rail retains the reading age on ${name}`] = async (t) => {
		const viewport = { width, height };
		await t.newContext({ viewport, screen: viewport, isMobile: mobile, hasTouch: mobile, serviceWorkers: 'block' });
		const now = Date.now();
		const updatedAt = new Date(now - 51.5 * 3_600_000).toISOString();
		const hours = Math.floor((now - Date.parse(updatedAt)) / 3_600_000);
		const age = `${Math.floor(hours / 24)}d ${hours % 24}h ago`;
		await t.app.stub('/api/accounts/dashboard', { ...homeAccounts(now), updatedAt });
		await t.app.stub('/api/claude/desktop-profiles', homeProfiles());
		await t.app.open({ page: 'home', query: `safe=${safe}` });
		await t.until('the dashboard shows the fixture age in the rail', (expected) =>
			document.documentElement.dataset.chrome === 'rail' &&
			document.querySelector('.rail-fresh .rf-t')?.textContent === expected, age, { timeout: 30000, hard: true });
		try {
			await t.context.setOffline(true);
			await t.until('the retained dashboard reports Offline', () =>
				document.querySelector('.rail-fresh[data-state="off"] .rf-w')?.textContent === 'Offline',
				null, { timeout: 30000, hard: true });
			const state = await t.page.locator('.rail-fresh').evaluate((fresh) => {
				const rail = fresh.closest('.rail');
				const lines = [...fresh.children].filter((el) => el.checkVisibility({ opacityProperty: true, visibilityProperty: true }));
				const boxes = lines.map((el) => el.getBoundingClientRect());
				const bounds = fresh.getBoundingClientRect();
				const controls = [...rail.querySelectorAll('a, button')].map((el) => el.getBoundingClientRect()).filter((box) => box.height);
				return {
					label: fresh.getAttribute('aria-label'), title: fresh.title, words: lines.map((el) => el.innerText.trim()),
					stacked: boxes.every((box, i) => box.height > 0 && (!i || box.top >= boxes[i - 1].bottom)),
					fits: fresh.scrollWidth <= fresh.clientWidth && rail.scrollHeight <= rail.clientHeight + 1 &&
						rail.scrollWidth <= rail.clientWidth && controls.length === 9 && rail.querySelector('.holo-entry')?.checkVisibility() &&
						bounds.top >= 0 && bounds.bottom <= innerHeight &&
						controls.every((box) => box.width >= 38 && box.height >= 38 && (box.bottom <= bounds.top || box.top >= bounds.bottom)),
				};
			});
			await t.equal('the accessible label includes the age', state.label, `Offline ${age} · old reading`);
			await t.equal('the tooltip matches the accessible label', state.title, state.label);
			await t.equal('the age and freshness are visible below Offline', state.words.join('|'), `Offline|${age}|old reading`);
			await t.check('the lines stack and clear the rail controls', state.stacked && state.fits, JSON.stringify(state));
		} finally {
			await t.context.setOffline(false);
		}
	};
}
