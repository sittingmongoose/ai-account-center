import { homeAccounts, homeProfiles } from '../home-fixture.mjs';

const TEXTS = [
	'Updated 23h 59m ago · old reading',
	'Offline 23h 59m ago · old reading',
	'Refreshing 23h 59m ago · old reading',
	'Offline 23h 59m ago · live',
];
const LONGEST = 'Refreshing 23h 59m ago · old reading';
const MADE_UP = [LONGEST, LONGEST, LONGEST].join(' · ');
const THEMES = ['light', 'dark'];
const FREE = 8;
const TIGHT = [1240, 1248, 1260, 1280, 1288, 1300, 1320, 1439, 1440];
const WIDTHS = [
	{ width: 1440, chrome: 'desk', line: true, brand: true, icons: true },
	{ width: 1439, chrome: 'desk', line: true, brand: false, icons: true },
	{ width: 1320, chrome: 'desk', line: true, brand: false, icons: true },
	{ width: 1300, chrome: 'desk', line: true, brand: false, icons: true },
	{ width: 1288, chrome: 'desk', line: true, brand: false, icons: true },
	{ width: 1280, chrome: 'desk', line: true, brand: false, icons: true },
	{ width: 1260, chrome: 'desk', line: true, brand: false, icons: true },
	{ width: 1248, chrome: 'desk', line: true, brand: false, icons: true },
	{ width: 1240, chrome: 'desk', line: true, brand: false, icons: true },
	{ width: 1180, chrome: 'desk', line: false, brand: false, icons: true },
	{ width: 1040, chrome: 'desk', line: false, brand: false, icons: true },
	{ width: 1024, chrome: 'desk', line: false, brand: false, icons: false },
	{ width: 820, chrome: 'desk', line: false, brand: false, icons: false },
	{ width: 720, chrome: 'phone', line: true, brand: false, icons: null },
	{ width: 390, chrome: 'phone', line: true, brand: false, icons: null },
	{ width: 320, chrome: 'phone', line: true, brand: false, icons: null },
];

const runningUpdate = () => ({
	job: {
		id: 'fixture-update',
		state: 'running',
		expectedResults: 70,
		results: Array.from({ length: 23 }, (_, index) => ({ appId: `app-${index}`, host: 'vm', status: 'running' })),
		hosts: { vm: { state: 'running' } },
	},
	done: false,
});

async function openHome(t, width, theme, { update = false, line = false } = {}) {
	await t.newContext({ viewport: { width, height: 900 }, deviceScaleFactor: 1, serviceWorkers: 'block' });
	await t.page.addInitScript((mode) => window.localStorage.setItem('aac-theme', mode), theme);
	await t.app.signIn();
	await t.app.stub('/api/accounts/dashboard', homeAccounts());
	await t.app.stub('/api/claude/desktop-profiles', homeProfiles());
	if (update) {
		await t.page.route(
			(u) => new URL(u).pathname === '/api/app-updates/status',
			(r) => r.fulfill({ json: runningUpdate() })
		);
	}
	await t.goto('/app/home', { settleMs: 300 });
	await t.until('the frame is drawn', () => !!document.querySelector('.shell'), null, { timeout: 60000, hard: true });
	await t.until(`the page is in the ${theme} theme`, (mode) => document.documentElement.dataset.theme === mode, theme, { timeout: 20000 });
	await t.page.addStyleTag({ content: 'html { overflow-y: scroll } html::-webkit-scrollbar { width: 15px }' });
	if (line) {
		await t.until(
			'the line says its own words',
			() => {
				const el = [...document.querySelectorAll('.status-line')].find((e) => e.getClientRects().length > 0);
				return !!el && el.textContent.trim() !== '';
			},
			null,
			{ timeout: 30000, hard: true }
		);
	}
}

const MEASURE = (job) => {
	const shown = (el) => {
		if (!el) return false;
		if (el.checkVisibility && !el.checkVisibility({ opacityProperty: true, visibilityProperty: true, contentVisibilityAuto: true })) {
			return false;
		}
		return [...el.getClientRects()].some((box) => box.width > 0.5 && box.height > 0.5);
	};
	const room = (el) => {
		if (el.clientWidth > 0) return el.clientWidth;
		const parent = el.parentElement;
		const style = getComputedStyle(parent);
		return parent.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
	};
	const edge = (el) => Math.round(el.getBoundingClientRect().right);
	const lines = [...document.querySelectorAll('.status-line')].filter(shown);
	const brand = document.querySelector('.chrome .brand-name');
	const iconSlots = [...document.querySelectorAll('.chrome .nav a .ic')];
	const chrome = document.querySelector('.chrome');
	const nav = chrome?.querySelector('.nav');
	const right = chrome?.querySelector('.chrome-right');
	const desk = document.documentElement.dataset.chrome === 'desk';
	const client = document.documentElement.clientWidth;
	const first = lines[0] ?? null;
	const title = first ? first.getAttribute('title') ?? '' : '';
	const words = first ? first.textContent.trim() : '';
	const navRight = () => (desk && nav && shown(nav) ? edge(nav) : null);
	const rightBox = () => {
		if (!(desk && right && shown(right))) return null;
		const buttons = [...right.children].filter(shown);
		return {
			left: Math.round(right.getBoundingClientRect().left),
			right: buttons.length > 0 ? Math.max(...buttons.map(edge)) : edge(right),
		};
	};
	const rows = job.texts.map((text) => {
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
				inside: edge(el) <= client,
			};
		});
		return { lines: measured, navRight: navRight(), rightBox: rightBox() };
	});
	return {
		theme: document.documentElement.dataset.theme,
		chrome: document.documentElement.dataset.chrome,
		brandShown: shown(brand),
		iconSlots: iconSlots.length,
		iconsShown: iconSlots.filter(shown).length,
		count: lines.length,
		client,
		window: window.innerWidth,
		title,
		words,
		ellipsis: first ? getComputedStyle(first).textOverflow === 'ellipsis' : false,
		pill: chrome?.querySelector('.upd-btn')?.textContent.trim() ?? '',
		holo: chrome?.querySelector('.holo-entry span')?.textContent.trim() ?? '',
		rows,
	};
};

async function measure(t, texts) {
	return t.page.evaluate(MEASURE, { texts });
}

async function readsTheHologram(t) {
	const field = (name) => `.hx[open] [data-ui="${name}"]`;
	await t.page.locator('.chrome .holo-entry').click();
	await t.until('the hologram opens', () => !!document.querySelector('.hx[open]'), null, { timeout: 60000, hard: true });
	await t.page.keyboard.press('Shift');
	await t.page.locator(field('moreOpen')).click();
	await t.page.locator('.hx[open][data-sheet="more"]').waitFor({ timeout: 20000 });
	await t.page.locator(field('inspect')).click();
	await t.until(
		'the hologram is being read',
		() => document.querySelector('.chrome .holo-entry span')?.textContent.trim() === 'Return to 3D',
		null,
		{ timeout: 30000, hard: true }
	);
}

async function runsAnUpdate(t) {
	await t.until(
		'the update button says Updating 23 of 70',
		() => document.querySelector('.chrome .upd-btn')?.textContent.trim() === 'Updating 23 of 70',
		null,
		{ timeout: 30000, hard: true }
	);
}

async function writesTheLine(t, text) {
	await t.page.evaluate((words) => {
		for (const el of document.querySelectorAll('.status-line')) {
			if (el.getClientRects().length > 0 && el.closest('.chrome')) el.textContent = words;
		}
	}, text);
}

async function judge(t, at, seen, { whole, texts = TEXTS }) {
	await t.equal(`${at}: the visible width is the window less a 15 px scroll bar`, seen.window - seen.client, 15);
	for (const [index, text] of texts.entries()) {
		const row = seen.rows[index] ?? { lines: [], navRight: null, rightBox: null };
		for (const line of row.lines) {
			if (whole === 'every') {
				await t.check(
					`${at} in the ${line.where}: "${text}" is whole`,
					line.whole,
					`${line.widest} px of ${line.room} px`
				);
			} else if (whole === 'ellipsis') {
				await t.check(
					`${at} in the ${line.where}: a made-up line gives way in an ellipsis, not in a wider header`,
					!line.whole && seen.ellipsis,
					`${line.widest} px of ${line.room} px, text-overflow ${seen.ellipsis ? 'ellipsis' : 'not ellipsis'}`
				);
			} else {
				await t.check(
					`${at} in the ${line.where}: "${text}" is whole, or else gives way in an ellipsis`,
					line.whole || (line.widest > line.room && seen.ellipsis),
					`${line.widest} px of ${line.room} px, text-overflow ${seen.ellipsis ? 'ellipsis' : 'not ellipsis'}`
				);
			}
			await t.check(
				`${at} in the ${line.where}: "${text}" stays inside the visible width`,
				line.inside,
				`the line ends outside the ${seen.client} px visible width`
			);
		}
		if (row.rightBox) {
			await t.check(
				`${at}: the last button stays ${FREE} px inside the visible width with "${text}"`,
				row.rightBox.right <= seen.client - FREE,
				`ends at ${row.rightBox.right} of ${seen.client} px visible`
			);
			await t.check(
				`${at}: the tabs and the buttons beside "${text}" do not overlap`,
				row.navRight <= row.rightBox.left,
				`tabs end at ${row.navRight}, buttons start at ${row.rightBox.left}`
			);
		}
	}
}

export const tests = {
	async 'the status line is whole exactly where it is shown, in light and dark'(t) {
		for (const theme of THEMES) {
			for (const want of WIDTHS) {
				await openHome(t, want.width, theme, { line: want.line });
				const seen = await measure(t, TEXTS);
				const at = `${want.width}px ${theme}`;
				await t.equal(`${at}: the page is in the ${theme} theme`, seen.theme, theme);
				await t.equal(`${at}: the layout is the ${want.chrome} one`, seen.chrome, want.chrome);
				await t.check(
					`${at}: the brand name is ${want.brand ? 'shown' : 'not shown'}`,
					seen.brandShown === want.brand,
					`brand name shown: ${seen.brandShown}`
				);
				if (want.icons !== null) {
					await t.equal(`${at}: the header carries five tab icons`, seen.iconSlots, 5);
					await t.check(
						`${at}: the five tab icons are ${want.icons ? 'shown' : 'not shown'}`,
						seen.iconsShown === (want.icons ? 5 : 0),
						`${seen.iconsShown} of ${seen.iconSlots} icons shown`
					);
				}
				if (!want.line) {
					await t.check(`${at}: no status line is shown here`, seen.count === 0, `${seen.count} lines shown`);
					continue;
				}
				await t.check(`${at}: one status line is shown here`, seen.count === 1, `${seen.count} lines shown`);
				await t.check(
					`${at}: the line keeps its whole words in its title`,
					seen.title !== '' && seen.title === seen.words,
					`title "${seen.title}" of the words "${seen.words}"`
				);
				await judge(t, `${at}, idle`, seen, { whole: 'every' });
			}
		}
	},

	async 'no button leaves the visible width in any state, at the widths that are tight'(t) {
		for (const theme of THEMES) {
			for (const width of TIGHT) {
				const at = `${width}px ${theme}`;

				await openHome(t, width, theme, { line: true });
				let seen = await measure(t, TEXTS);
				await t.equal(`${at} idle: the hologram button says Hologram`, seen.holo, 'Hologram');
				await t.equal(`${at} idle: the update button says Update apps`, seen.pill, 'Update apps');
				await judge(t, `${at}, idle`, seen, { whole: 'every' });

				await readsTheHologram(t);
				seen = await measure(t, TEXTS);
				await judge(t, `${at}, the hologram being read`, seen, { whole: 'every' });

				await openHome(t, width, theme, { update: true, line: true });
				await runsAnUpdate(t);
				seen = await measure(t, TEXTS);
				await judge(t, `${at}, an update running`, seen, { whole: 'every' });

				await readsTheHologram(t);
				seen = await measure(t, [LONGEST]);
				await judge(t, `${at}, both with the longest text`, seen, { whole: width >= 1320 ? 'every' : 'may cut', texts: [LONGEST] });

				await writesTheLine(t, MADE_UP);
				seen = await measure(t, [MADE_UP]);
				await judge(t, `${at}, both with a line three times as long`, seen, { whole: 'ellipsis', texts: [MADE_UP] });
			}
		}
	},

	async 'the pictures at 1240 and 1280, idle and with both'(t) {
		for (const theme of THEMES) {
			for (const width of [1240, 1280]) {
				await openHome(t, width, theme, { line: true });
				await writesTheLine(t, LONGEST);
				await t.shot(`header-${width}-${theme}-idle`, `the longest status words at ${width} px in ${theme}, idle`);

				await openHome(t, width, theme, { update: true, line: true });
				await runsAnUpdate(t);
				await readsTheHologram(t);
				await writesTheLine(t, LONGEST);
				await t.shot(`header-${width}-${theme}-both`, `an update running and the hologram being read at ${width} px in ${theme}`);
			}
		}
	},

	async 'the pictures at 1440 and 390, light and dark'(t) {
		for (const theme of THEMES) {
			for (const width of [1440, 390]) {
				await openHome(t, width, theme, { line: true });
				await writesTheLine(t, 'Offline 23h 59m ago · old reading');
				await t.shot(`status-line-${width}-${theme}`, `the longest status words at ${width} px in ${theme}`);
			}
		}
	},
};
