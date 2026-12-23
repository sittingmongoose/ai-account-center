import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const LEPTOS = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../leptos');
const DESIGN = fs.readFileSync(path.join(LEPTOS, 'fixtures', 'status-design-view.json'), 'utf8');
const DAY = 86_400_000;
const LABELS = { vm: 'the VM', mac: 'the Mac', nas1: 'Nas1', odroid: 'Odroid' };

const FORMATS = [
	{ name: 'desktop', w: 1440, h: 900, safe: '0,0,0,0', mobile: false },
	{ name: 'phone', w: 402, h: 812, safe: '0,0,34,0', mobile: true },
];

const list = (machine, state, ageMs) => ({
	machine,
	label: LABELS[machine],
	state,
	...(ageMs === undefined ? {} : { readAtMs: Date.now() - ageMs }),
});

const titled = (update, id, title, machine, silent) => ({
	...update,
	id,
	title,
	machine,
	who: null,
	board: null,
	...(silent ? { reportState: 'none', reported: null, refusal: null, now: null, blocked: null, looping: null } : {}),
});

function answered(pinned) {
	const view = JSON.parse(DESIGN);
	view.refresh.pollSeconds = 600;
	view.pinned = pinned(view.pinned.updates);
	return view;
}

const partCount = () => answered(([one, two, three]) => ({
	asOfMs: Date.now(),
	head: '3 pinned so far, waiting for 2 computers · 1 looping',
	counts: { pinned: 3, looping: 0, waitingOnYou: 0 },
	lists: [list('vm', 'saved', 3 * DAY), list('mac', 'saved', 2 * 3_600_000), list('nas1', 'waiting'), list('odroid', 'waiting')],
	machineProblems: [],
	statusProblems: [],
	updates: [
		titled(one, 'pin-garden', 'Garden planner', 'vm'),
		titled(two, 'pin-recipes', 'Recipe search', 'mac'),
		titled(three, 'pin-trip', 'Trip packing list', 'vm', true),
	],
}));

const nothingYet = (unavailable, lists) => answered(() => ({ unavailable, lists, machineProblems: [], statusProblems: [] }));

const savedEmpty = () => answered(() => ({
	asOfMs: Date.now(),
	head: '0 pinned in T3',
	counts: { pinned: 0, looping: 0, waitingOnYou: 0 },
	lists: Object.keys(LABELS).map((machine) => list(machine, 'saved', 3 * DAY)),
	machineProblems: [],
	statusProblems: [],
	updates: [],
}));

async function openStatus(t, format, view) {
	await t.newContext({
		viewport: { width: format.w, height: format.h },
		deviceScaleFactor: format.mobile ? 2 : 1,
		isMobile: format.mobile,
		hasTouch: format.mobile,
		serviceWorkers: 'block',
	});
	await t.app.signIn();
	await t.page.route((url) => new URL(url).pathname === '/api/status', (route) => route.fulfill({ json: view }));
	await t.goto(`/app/status?e2e&safe=${format.safe}`, { settleMs: 300 });
	await t.until('the pinned threads are drawn', () => !!document.querySelector('.sec-pinned .plate-head') && !document.querySelector('.boot-splash'), null, { timeout: 60000, hard: true });
}

const shown = (t) => t.page.evaluate(() => {
	const section = document.querySelector('.sec-pinned');
	const words = (el) => el.textContent.replace(/\s+/g, ' ').trim();
	const seen = (selector) => [...section.querySelectorAll(selector)]
		.filter((el) => {
			const box = el.getBoundingClientRect();
			return box.width > 0 && box.height > 0 && box.left >= 0 && box.right <= innerWidth && !el.closest('details:not([open])');
		});
	const row = (el) => [words(el.querySelector('.c2-title, b')), words(el.querySelector('.c2-saved') ?? document.createElement('i'))];
	return {
		header: seen('.plate-meta').map(words).join(''),
		lines: seen('.c2-lists span').map(words),
		rows: seen('.c2-row, .c2-silent li').map(row).sort(),
		marks: seen('.c2-saved').length,
		empty: seen(':scope > .empty').map(words).join(''),
	};
});

export const tests = {
	async 'status start: a saved list says so with its age in the header and on its rows'(t) {
		for (const format of FORMATS) {
			await openStatus(t, format, partCount());
			for (const theme of ['light', 'dark']) {
				await t.page.evaluate((mode) => document.documentElement.setAttribute('data-theme', mode), theme);
				const page = await shown(t);
				const where = `${format.name} ${theme}`;
				await t.check(`${where}: the header says the count is a part of it`, page.header.startsWith('3 pinned so far, waiting for 2 computers'), page.header);
				await t.check(`${where}: the header says the lists are saved and how old the oldest is`, page.header.includes('2 lists saved, oldest 3 d ago'), page.header);
				await t.equal(`${where}: every computer is named in view`, page.lines, ['Saved 3 d ago: VM', 'Saved 2 h ago: Mac', 'Not answered yet: Nas1, Odroid']);
				await t.equal(`${where}: each row says how old its list is`, page.rows, [
					['Garden planner', 'Saved list, 3 d ago'],
					['Recipe search', 'Saved list, 2 h ago'],
					['Trip packing list', 'Saved list, 3 d ago'],
				]);
				await t.equal(`${where}: every mark is in view`, page.marks, 3);
				await t.crop(`status-start-${format.name}-${theme}`, '.sec-pinned', `${where}: the header, the line under it and the saved marks read well together`);
			}
			await t.audit(`status start ${format.name}`);
		}
	},

	async 'status start: the page never says nothing is pinned while a computer is unread'(t) {
		const waiting = ['vm', 'mac', 'nas1'].map((machine) => list(machine, 'waiting'));
		for (const format of FORMATS) {
			for (const [name, view, header, empty, lines] of [
				['one empty answer', nothingYet('waiting for 3 computers; the others have no pinned threads', waiting), '', 'Waiting for 3 computers; the others have no pinned threads.', ['Not answered yet: VM, Mac, Nas1']],
				['nobody answered', nothingYet('the pinned threads have not been read yet', undefined), '', 'The pinned threads have not been read yet.', []],
				['every saved list is empty', savedEmpty(), '0 pinned in T3, 4 lists saved 3 d ago', 'No threads were pinned when these lists were saved.', ['Saved 3 d ago: VM, Mac, Nas1, Odroid']],
			]) {
				await openStatus(t, format, view);
				const page = await shown(t);
				await t.equal(`${format.name}, ${name}: the header`, page.header, header);
				await t.equal(`${format.name}, ${name}: the sentence`, page.empty, empty);
				await t.equal(`${format.name}, ${name}: the line`, page.lines, lines);
			}
			await t.crop(`status-start-${format.name}-empty`, '.sec-pinned', `${format.name}: saved empty lists`);
		}
	},
};
