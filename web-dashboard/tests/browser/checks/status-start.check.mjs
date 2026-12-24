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
	view.generatedAt = new Date().toISOString();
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

const noReport = (update, id, title, machine, state, note) => ({
	...titled(update, id, title, machine, true),
	reportState: state,
	displayState: state === 'none' ? 'notReporting' : state,
	reportNote: note,
	percent: null,
	left: null,
	done: null,
	stages: null,
	deliverables: null,
	state: null,
	goal: null,
	title,
	updated: null,
	statusUpdated: null,
	heartbeat: null,
	waits: [],
});

function reportsAre(state, detail, note) {
	const reportState = state === 'ok' ? 'none' : 'notRead';
	const view = answered(([one, two]) => ({
		asOfMs: Date.now(),
		head: '2 pinned in T3',
		counts: { pinned: 2, looping: 0, waitingOnYou: 0 },
		lists: [list('vm', 'saved', 3 * DAY), list('mac', 'saved', 2 * 3_600_000)],
		machineProblems: [],
		statusProblems: [],
		updates: [
			noReport(one, 'pin-garden', 'Garden planner', 'vm', reportState, note),
			noReport(two, 'pin-recipes', 'Recipe search', 'mac', reportState, note),
		],
	}));
	view.cards.open = [];
	view.reportProblems = [];
	Object.assign(view.sources.find((source) => source.id === 'agent-reports'), { state, detail });
	return view;
}

const clockOff = (minutes) => {
	const Real = Date;
	const shift = minutes * 60_000;
	globalThis.Date = class extends Real {
		constructor(...given) {
			super(...(given.length ? given : [Real.now() + shift]));
		}
		static now() {
			return Real.now() + shift;
		}
	};
};

async function openStatus(t, format, view, clockMinutes = 0) {
	await t.newContext({
		viewport: { width: format.w, height: format.h },
		deviceScaleFactor: format.mobile ? 2 : 1,
		isMobile: format.mobile,
		hasTouch: format.mobile,
		serviceWorkers: 'block',
	});
	await t.app.signIn();
	if (clockMinutes) await t.page.addInitScript(clockOff, clockMinutes);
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

const saidOfReports = (t) => t.page.evaluate(() => {
	const words = (el) => (el?.textContent ?? '').replace(/\s+/g, ' ').trim();
	const pinned = document.querySelector('.sec-pinned');
	const questions = document.querySelector('.sec-questions');
	return {
		groups: [...pinned.querySelectorAll('.c2-group')].map(words),
		notes: [...pinned.querySelectorAll('.c2-row .c2-l2')].map(words),
		opened: words(pinned.querySelector('.c2-pane .c2-quiet')),
		claims: ['Not reporting', 'no report yet', 'agent-report update', 'not said', 'Working', 'Thin report'].filter((claim) => words(pinned).includes(claim)),
		questions: [words(questions.querySelector('.plate-meta')), words(questions.querySelector('.q-empty'))],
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

	async 'status start: a pin claims nothing about a report that is not read'(t) {
		for (const format of FORMATS) {
			for (const [name, state, detail, note] of [
				['before the first scan', 'missing', 'Waiting for the first scan.', 'Its report is not read yet.'],
				['after a scan that failed', 'error', 'The agent reports folder could not be listed.', 'Its report could not be read. The agent reports folder could not be listed.'],
			]) {
				await openStatus(t, format, reportsAre(state, detail, note));
				const page = await saidOfReports(t);
				const where = `${format.name}, ${name}`;
				await t.equal(`${where}: one group, by what is known`, page.groups, ['Report not read 2']);
				const short = `${note.split('. ')[0].replace(/\.$/, '')}.`;
				await t.equal(`${where}: each row says only that`, page.notes, [short, short]);
				await t.equal(`${where}: the opened thread says it in full`, page.opened, note);
				await t.equal(`${where}: nothing is claimed about a report`, page.claims, []);
				await t.equal(`${where}: the questions are unknown`, page.questions, ['Unknown', `Questions are unknown. ${detail}`]);
				await t.equal(`${where}: each row says how old its list is`, (await shown(t)).rows, [['Garden planner', 'Saved list, 3 d ago'], ['Recipe search', 'Saved list, 2 h ago']]);
				for (const theme of ['light', 'dark']) {
					await t.page.evaluate((mode) => document.documentElement.setAttribute('data-theme', mode), theme);
					await t.crop(`status-start-unread-${state}-${format.name}-${theme}`, '.sec-pinned', `${where}, ${theme}: calm rows, no claim about a report`);
				}
				await t.crop(`status-start-questions-${state}-${format.name}`, '.sec-questions', `${where}: the questions are unknown`);
			}
			await t.audit(`status start unread ${format.name}`);
			await openStatus(t, format, reportsAre('ok', 'Read 1:00 PM.', "This thread doesn't report its status yet."));
			const read = await saidOfReports(t);
			await t.equal(`${format.name}, after the scan: the silent pins are not reporting`, read.groups, ['Not reporting 2']);
			await t.equal(`${format.name}, after the scan: no questions`, read.questions, ['None waiting', 'No questions waiting.']);
		}
	},

	async 'status start: the age of a saved list does not follow the clock of the browser'(t) {
		for (const minutes of [-10, 0, 10]) {
			const saved = Date.now() - 30 * 60_000;
			const view = answered(([one]) => ({
				asOfMs: Date.now(),
				head: '1 pinned in T3',
				counts: { pinned: 1, looping: 0, waitingOnYou: 0 },
				lists: [{ ...list('vm', 'saved', 0), readAtMs: saved }],
				machineProblems: [],
				statusProblems: [],
				updates: [titled(one, 'pin-garden', 'Garden planner', 'vm')],
			}));
			view.generatedAt = new Date(saved + 30 * 60_000).toISOString();
			await openStatus(t, FORMATS[0], view, minutes);
			const page = await shown(t);
			const where = `browser clock ${minutes} min off`;
			await t.equal(`${where}: the header`, page.header, '1 pinned in T3, 1 list saved 30 min ago');
			await t.equal(`${where}: the line`, page.lines, ['Saved 30 min ago: VM']);
			await t.equal(`${where}: the row`, page.rows, [['Garden planner', 'Saved list, 30 min ago']]);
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
