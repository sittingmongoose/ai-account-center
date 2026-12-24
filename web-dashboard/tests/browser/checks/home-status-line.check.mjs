import { homeAccounts, homeProfiles } from '../home-fixture.mjs';

const TEXTS = [
	'Updated 23h 59m ago · old reading',
	'Offline 23h 59m ago · old reading',
	'Refreshing 23h 59m ago · old reading',
	'Offline 23h 59m ago · live',
];
const THEMES = ['light', 'dark'];
const WIDTHS = [
	{ width: 1440, chrome: 'desk', line: true, brand: true, icons: true },
	{ width: 1439, chrome: 'desk', line: true, brand: false, icons: true },
	{ width: 1280, chrome: 'desk', line: true, brand: false, icons: true },
	{ width: 1260, chrome: 'desk', line: true, brand: false, icons: true },
	{ width: 1240, chrome: 'desk', line: true, brand: false, icons: true },
	{ width: 1180, chrome: 'desk', line: false, brand: false, icons: true },
	{ width: 1040, chrome: 'desk', line: false, brand: false, icons: true },
	{ width: 1024, chrome: 'desk', line: false, brand: false, icons: false },
	{ width: 820, chrome: 'desk', line: false, brand: false, icons: false },
	{ width: 720, chrome: 'phone', line: true, brand: false, icons: null },
	{ width: 390, chrome: 'phone', line: true, brand: false, icons: null },
	{ width: 320, chrome: 'phone', line: true, brand: false, icons: null },
];

async function openHome(t, width, theme) {
	await t.newContext({ viewport: { width, height: 900 }, deviceScaleFactor: 1, serviceWorkers: 'block' });
	await t.page.addInitScript((mode) => window.localStorage.setItem('aac-theme', mode), theme);
	await t.app.signIn();
	await t.app.stub('/api/accounts/dashboard', homeAccounts());
	await t.app.stub('/api/claude/desktop-profiles', homeProfiles());
	await t.goto('/app/home', { settleMs: 300 });
	await t.until('the frame is drawn', () => !!document.querySelector('.shell'), null, { timeout: 60000, hard: true });
	await t.until(`the page is in the ${theme} theme`, (mode) => document.documentElement.dataset.theme === mode, theme, { timeout: 20000 });
}

const MEASURE = (job) => {
	const visible = (el) => el.getClientRects().length > 0;
	const room = (el) => {
		if (el.clientWidth > 0) return el.clientWidth;
		const parent = el.parentElement;
		const style = getComputedStyle(parent);
		return parent.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
	};
	const edge = (el) => Math.round(el.getBoundingClientRect().right);
	const lines = [...document.querySelectorAll('.status-line')].filter(visible);
	const brand = document.querySelector('.chrome .brand-name');
	const iconSlots = [...document.querySelectorAll('.chrome .nav a .ic')];
	const chrome = document.querySelector('.chrome');
	const nav = chrome?.querySelector('.nav');
	const right = chrome?.querySelector('.chrome-right');
	const desk = document.documentElement.dataset.chrome === 'desk';
	const navRight = () => (desk && nav && visible(nav) ? edge(nav) : null);
	const rightBox = () => {
		if (!(desk && right && visible(right))) return null;
		const buttons = [...right.children].filter(visible);
		return {
			left: Math.round(right.getBoundingClientRect().left),
			right: buttons.length > 0 ? Math.max(...buttons.map(edge)) : edge(right),
		};
	};
	return {
		theme: document.documentElement.dataset.theme,
		chrome: document.documentElement.dataset.chrome,
		brandShown: !!brand && visible(brand),
		iconSlots: iconSlots.length,
		iconsShown: iconSlots.filter(visible).length,
		count: lines.length,
		viewport: window.innerWidth,
		rows: job.texts.map((text) => {
			const measured = lines.map((el) => {
				el.textContent = text;
				const range = document.createRange();
				range.selectNodeContents(el);
				const widest = Math.max(0, ...[...range.getClientRects()].map((r) => r.width));
				const space = room(el);
				return {
					where: el.closest('.chrome') ? 'chrome' : el.closest('.topbar') ? 'topbar' : 'elsewhere',
					widest: Math.round(widest),
					room: Math.round(space),
					whole: widest <= space + 0.5,
					inside: edge(el) <= window.innerWidth,
				};
			});
			return { lines: measured, navRight: navRight(), rightBox: rightBox() };
		}),
	};
};

export const tests = {
	async 'the status line is whole exactly where it is shown, in light and dark'(t) {
		for (const theme of THEMES) {
			for (const want of WIDTHS) {
				await openHome(t, want.width, theme);
				const seen = await t.page.evaluate(MEASURE, { texts: TEXTS });
				const at = `${want.width}px ${theme}`;
				await t.equal(`${at}: the page is in the ${theme} theme`, seen.theme, theme);
				await t.equal(`${at}: the layout is the ${want.chrome} one`, seen.chrome, want.chrome);
				await t.check(
					`${at}: the brand name is ${want.brand ? 'shown' : 'not shown'}`,
					seen.brandShown === want.brand,
					`brand name shown: ${seen.brandShown}`
				);
				if (want.icons !== null) {
					const all = want.icons ? seen.iconSlots : 0;
					await t.check(
						`${at}: the ${seen.iconSlots} tab icons are ${want.icons ? 'shown' : 'not shown'}`,
						seen.iconsShown === all,
						`${seen.iconsShown} of ${seen.iconSlots} icons shown`
					);
				}
				if (!want.line) {
					await t.check(`${at}: no status line is shown here`, seen.count === 0, `${seen.count} lines shown`);
					continue;
				}
				await t.check(`${at}: one status line is shown here`, seen.count === 1, `${seen.count} lines shown`);
				for (const [index, text] of TEXTS.entries()) {
					const row = seen.rows[index] ?? { lines: [], navRight: null, rightBox: null };
					for (const line of row.lines) {
						await t.check(
							`${at} in the ${line.where}: "${text}" is whole`,
							line.whole,
							`${line.widest} px of ${line.room} px`
						);
						await t.check(
							`${at} in the ${line.where}: "${text}" stays inside the viewport`,
							line.inside,
							`the line ends outside the ${seen.viewport} px viewport`
						);
					}
					if (row.rightBox) {
						await t.check(
							`${at}: the button row stays inside the viewport with "${text}"`,
							row.rightBox.right <= seen.viewport,
							`ends at ${row.rightBox.right} of ${seen.viewport} px`
						);
						await t.check(
							`${at}: the tabs and the buttons beside "${text}" do not overlap`,
							row.navRight <= row.rightBox.left,
							`tabs end at ${row.navRight}, buttons start at ${row.rightBox.left}`
						);
					}
				}
			}
		}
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
