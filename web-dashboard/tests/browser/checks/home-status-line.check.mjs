import { homeAccounts, homeProfiles } from '../home-fixture.mjs';

const WIDTHS = [1440, 1280, 1260, 1240, 1180, 1024, 820, 720, 390, 320];
const THEMES = ['light', 'dark'];
const TEXTS = [
	'Updated 23h 59m ago · old reading',
	'Offline 23h 59m ago · old reading',
	'Refreshing 23h 59m ago · old reading',
	'Offline 23h 59m ago · live',
];

async function openHome(t, width, theme) {
	await t.newContext({ viewport: { width, height: 900 }, deviceScaleFactor: 1, serviceWorkers: 'block' });
	await t.app.signIn();
	await t.app.stub('/api/accounts/dashboard', homeAccounts());
	await t.app.stub('/api/claude/desktop-profiles', homeProfiles());
	await t.goto('/app/home', { settleMs: 300 });
	await t.until('the frame is drawn', () => !!document.querySelector('.shell'), null, { timeout: 60000, hard: true });
	await t.page.evaluate((mode) => {
		document.documentElement.setAttribute('data-theme', mode);
		window.localStorage.setItem('aac-theme', mode);
	}, theme);
	await t.page.waitForTimeout(120);
}

const MEASURE = (texts) => {
	const shown = () => [...document.querySelectorAll('.status-line')].filter((el) => el.getClientRects().length > 0 && el.clientWidth > 0);
	const box = (el) => {
		const r = el.getBoundingClientRect();
		return { left: Math.round(r.left), right: Math.round(r.right) };
	};
	return texts.map((text) => {
		const lines = shown().map((el) => {
			el.textContent = text;
			return {
				where: el.closest('.chrome') ? 'chrome' : el.closest('.topbar') ? 'topbar' : 'elsewhere',
				scroll: el.scrollWidth,
				client: el.clientWidth,
				whole: el.scrollWidth <= el.clientWidth,
			};
		});
		const chrome = document.querySelector('.chrome');
		const nav = chrome?.querySelector('.nav');
		const right = chrome?.querySelector('.chrome-right');
		const rowShown = !!chrome && chrome.getClientRects().length > 0 && !!nav && !!right;
		return {
			text,
			lines,
			navRight: rowShown ? box(nav).right : null,
			rightBox: rowShown ? box(right) : null,
			viewport: window.innerWidth,
		};
	});
};

export const tests = {
	async 'the status line is whole at every width it is shown, in light and dark'(t) {
		const unshown = [];
		for (const theme of THEMES) {
			for (const width of WIDTHS) {
				await openHome(t, width, theme);
				const rows = await t.page.evaluate(MEASURE, TEXTS);
				const lines = rows.flatMap((row) => row.lines);
				if (lines.length === 0) {
					unshown.push(`${width}/${theme}`);
					continue;
				}
				for (const row of rows) {
					for (const line of row.lines) {
						await t.check(
							`${width}px ${theme} in the ${line.where}: "${row.text}" is whole`,
							line.whole,
							`${line.scroll} px of ${line.client} px`
						);
					}
					if (row.rightBox) {
						await t.check(
							`${width}px ${theme}: the button row stays inside the viewport with "${row.text}"`,
							row.rightBox.right <= row.viewport,
							`ends at ${row.rightBox.right} of ${row.viewport} px`
						);
						await t.check(
							`${width}px ${theme}: the tabs and the buttons beside "${row.text}" do not overlap`,
							row.navRight <= row.rightBox.left,
							`tabs end at ${row.navRight}, buttons start at ${row.rightBox.left}`
						);
					}
				}
			}
		}
		await t.check('every width the line is not shown at is named', true, unshown.length ? `not shown: ${unshown.join(', ')}` : 'shown everywhere');
	},

	async 'the pictures at 1440 and 390, light and dark'(t) {
		for (const theme of THEMES) {
			for (const width of [1440, 390]) {
				await openHome(t, width, theme);
				await t.page.evaluate(() => {
					for (const el of document.querySelectorAll('.status-line')) {
						if (el.getClientRects().length > 0) el.textContent = 'Offline 23h 59m ago · old reading';
					}
				});
				await t.shot(`status-line-${width}-${theme}`, `the longest status words at ${width} px in ${theme}`);
			}
		}
	},
};
