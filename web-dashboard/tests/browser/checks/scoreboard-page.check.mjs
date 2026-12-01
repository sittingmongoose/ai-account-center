// The Model Scoreboard page (Leptos, /app/scoreboard): verdicts by model and effort. The real server reads the kit's
// fixture runs and catalog (scripts/scoreboard-fixture.mjs) in its temporary home; most layout checks render the golden
// fixture view, and the source-health checks damage a run file in the server's fixture and render the live server's
// own `/api/scoreboard` answer. Synthetic data only.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const LEPTOS = path.resolve(HERE, '../../../leptos');
const fixture = (name) => JSON.parse(fs.readFileSync(path.join(LEPTOS, 'fixtures', name), 'utf8'));

/** The live server's Scoreboard view, read fresh from this page (signed in). */
const serverView = (t) => t.page.evaluate(async () => {
	const response = await fetch('/api/scoreboard', { credentials: 'same-origin', cache: 'reload' });
	return response.ok ? response.json() : null;
});

/** The newest copy (highest seq) of run `id` in the kit server's reports folder (scripts/scoreboard-fixture.mjs). */
function newestRunFile(reports, id) {
	const writers = path.join(reports, 'v1', 'writers');
	const copies = [];
	for (const writer of fs.readdirSync(writers)) {
		const runs = path.join(writers, writer, 'runs');
		if (!fs.existsSync(runs)) continue;
		for (const day of fs.readdirSync(runs)) {
			const file = path.join(runs, day, `${id}.json`);
			if (fs.existsSync(file)) copies.push({ file, seq: JSON.parse(fs.readFileSync(file, 'utf8')).seq ?? 0 });
		}
	}
	if (!copies.length) throw new Error(`expected ${id} in the kit's scoreboard fixture`);
	return copies.sort((a, b) => b.seq - a.seq)[0].file;
}

/**
 * Against the built server (no page stubs): once the server has read the fixture runs, run `corruptId`'s file is
 * damaged in place (NUL bytes, as a Mac SMB append leaves it), while `vm.scoreboard-lead--damaged.json` was never
 * readable. Once the live `/api/scoreboard` shows the failure on the Opus 5.5 xhigh row, `use(view, failedAt)` runs
 * the page checks against the same live server. The file is restored afterwards, so later checks see the fixture.
 */
async function withUnreadableRun(t, corruptId, use) {
	await t.app.signIn();
	// t.until runs its predicate in the page, so it reads the server itself.
	await t.until('the server has read the fixture runs', async () => {
		const response = await fetch('/api/scoreboard', { credentials: 'same-origin', cache: 'reload' });
		if (!response.ok) return false;
		const view = await response.json();
		return Array.isArray(view.uses) && view.uses.length > 0 && (view.history?.runs ?? 0) > 0 && !!view.byModel;
	}, null, { timeout: 60000, hard: true });
	const before = await serverView(t);
	const beforeAsOf = opusXhigh(before)?.asOf ?? null;
	const file = newestRunFile(t.state.reports, corruptId);
	const original = fs.readFileSync(file);
	const failedAt = Date.now();
	fs.writeFileSync(file, Buffer.from('{"schema":\0\0\0'));
	try {
		// Read the live server until a settled answer (not a refreshing older view) carries the failure; the page then
		// renders exactly that answer. The owned run ingest rescans the share every 2 minutes (PASS_MS in
		// crates/aac-http/src/scoreboard_owned.rs), so allow more than two passes.
		let view = null;
		const seen = [];
		const deadline = Date.now() + 300_000;
		while (Date.now() < deadline && !view) {
			const read = await serverView(t);
			const row = opusXhigh(read);
			seen.push(read ? `${read.refreshing ? 'R' : '-'}${row?.sourceState ?? 'ok'}/${read.sources?.[0]?.state}/${Math.round(read.cacheAgeSeconds ?? -1)}` : 'null');
			const freshFailure = row?.sourceState === 'unreadable'
				&& Date.parse(row.asOf) >= failedAt - 2000
				&& row.asOf !== beforeAsOf;
			if (read && read.refreshing !== true && freshFailure) view = read;
			else await t.page.waitForTimeout(1000);
		}
		await t.check(`the live server reports ${corruptId} unreadable on ${OPUS_XHIGH}`, !!view, `no settled view with the failure within 300 s: ${seen.slice(0, 6).join(' ')} ... ${seen.slice(-6).join(' ')}`, { hard: true });
		await use(view, failedAt);
	} finally {
		fs.writeFileSync(file, original);
	}
}
const OPUS_XHIGH = 'anthropic/claude-opus-5-5|claude-code|xhigh';
const opusXhigh = (view) => view?.byModel?.views?.[0]?.models?.find((m) => m.key === OPUS_XHIGH);
/** The live chip text: the failure is seconds old, so "just now" or a few minutes. */
const CACHED_CHIP = /^Cached · (just now|\d+m ago)$/;
const PHONE = { viewport: { width: 402, height: 874 }, isMobile: true, hasTouch: true, deviceScaleFactor: 2 };
const FORMATS = [
	{ name: 'desktop', w: 1440, h: 900, safe: '0,0,0,0', mobile: false },
	// The installed app's real poses (review U7): no top inset on the iPhone or the open Duo, the folded Duo turned.
	{ name: 'iphone', w: 402, h: 812, safe: '0,0,34,0', mobile: true },
	{ name: 'duo-folded', w: 466, h: 678, safe: '0,84,34,0', mobile: true },
	{ name: 'duo-folded-turned', w: 678, h: 466, safe: '0,84,34,0', mobile: true },
	{ name: 'duo-open-upright', w: 669, h: 869, safe: '0,0,34,0', mobile: true },
	{ name: 'duo-portrait', w: 669, h: 951, safe: '82,0,34,0', mobile: true },
	{ name: 'duo-landscape', w: 951, h: 669, safe: '0,84,34,0', mobile: true },
];

async function stubBoard(t, change = (view) => view) {
	const view = change({ ...fixture('scoreboard-view.json'), byModel: fixture('scoreboard-by-model.json') });
	await t.page.route((u) => new URL(u).pathname === '/api/scoreboard', (r) => r.fulfill({ json: view }));
}

async function openBoard(t, query = '', change) {
	await t.app.signIn();
	await stubBoard(t, change);
	await t.goto(`/app/scoreboard${query}`, { settleMs: 300 });
	await t.page.waitForSelector('.picks');
}

// The fixture's runs not scored (leptos/fixtures/scoreboard-view.json `unscored`): 4 + 12 + 3 + 23 + 6. The 4 unreadable
// are run files, so the head says "runs and run files" (scoreboard.rs `unscored_unit`).
const UNSCORED_LINE = '48 runs and run files not scored: 4 unreadable, 12 unknown model, 3 unknown task type, 23 no task type, 6 no model';
const lineText = (t) => t.page.evaluate(() => document.querySelector('.sb-unscored summary')?.textContent.replace(/\s+/g, ' ').trim() ?? null);
/** The list under the line: whether it shows, floats (a hover) or sits in the flow (open), and its box. */
const listState = (t) => t.page.evaluate(() => {
	const list = document.querySelector('.sb-unscored .sbu-list');
	const cs = getComputedStyle(list);
	const r = list.getBoundingClientRect();
	return { shown: cs.display !== 'none' && list.innerText.trim() !== '', floating: cs.position === 'absolute', open: document.querySelector('.sb-unscored > details').open, left: r.left, right: r.right, top: r.top, bottom: r.bottom };
});
const stackTop = (t) => t.page.evaluate(() => document.querySelector('.sb-stack').getBoundingClientRect().top);

// Scoreboard v2 (owner 2026-11-13): the by-model rows grouped Family > Model > Effort, sorted and filtered. Synthetic
// keys for the golden fixture's seven rows, shaped like native/aac-status `group_keys`.
const KEYS = (family, modelOrder, effortOrder, verdicts, runs, extra = {}) => ({
	family, modelOrder, effortOrder, verdicts, rank: null, runs, passed: null, decided: null, cost: null, costUnit: null, costJob: null, lastRunAt: null, ...extra,
});
const ROW_KEYS = {
	'anthropic/claude-opus-5-5|claude-code|xhigh': KEYS('anthropic', 0, 5, [2, 0, 0], 28, { rank: 1, passed: 18, decided: 20, lastRunAt: '2026-11-13T10:00:00Z' }),
	'anthropic/claude-opus-5-5|claude-code|high': KEYS('anthropic', 0, 4, [0, 1, 0], 8, { passed: 5, decided: 8 }),
	'openai/gpt-6.1-sol|codex|high': KEYS('openai', 4, 4, [1, 1, 0], 29, { rank: 2, passed: 20, decided: 25, lastRunAt: '2026-11-13T12:00:00Z' }),
	'zai/glm-5.3|zcode|max': KEYS('zai', 8, 6, [0, 1, 0], 6, { cost: 0.4, costUnit: 'credits per task', costJob: 'Build' }),
	'openai/gpt-6.1-sol|codex|medium': KEYS('openai', 4, 3, [0, 0, 0], 5),
	'anthropic/claude-haiku-5-5|claude-code|': KEYS('anthropic', 2, 100, [0, 0, 0], 5),
	'anthropic/claude-sonnet-5-5|claude-code|': KEYS('anthropic', 1, 100, [0, 0, 0], 4),
};
const withGroups = (view) => ({
	...view,
	groups: {
		families: [
			{ id: 'anthropic', label: 'Anthropic · Claude', short: 'Claude', order: 1 },
			{ id: 'openai', label: 'OpenAI · GPT, Codex', short: 'GPT', order: 2 },
			{ id: 'zai', label: 'Z.ai · GLM', short: 'GLM', order: 5 },
			{ id: 'none', label: 'Not in the catalog', short: 'Other', order: 1000 },
		],
		efforts: ['none', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max', 'ultrathink'],
		views: { pipeline: ROW_KEYS, 'pm-users': ROW_KEYS },
	},
	filters: { available: true, from: null, to: null, source: 'all', taskType: null, taskTypes: [{ id: 'build', label: 'Build' }, { id: 'review', label: 'Review' }] },
	history: { store: 'on', runs: 3236, importing: false },
});
/** The matrix's body rows as short words: "# family", "= model", or the first cell's text. */
const matrixLines = (t) => t.page.evaluate(() => [...document.querySelectorAll('.sb-matrix tbody tr')].map((tr) => {
	if (tr.classList.contains('sb-fam')) return `# ${tr.querySelector('.lbl-long').textContent.trim()}`;
	if (tr.classList.contains('sb-mod')) return `= ${tr.textContent.trim()}`;
	return `${tr.classList.contains('sub') ? '  ' : ''}${tr.querySelector('td .t').textContent.replace(/\s+/g, ' ').trim()}`;
}));

/** Locates a desktop matrix row by model name and optional effort, whether grouped (.sb-mod + .sub) or flat. */
async function findMatrixRow(t, model, effort = null) {
	const index = await t.page.evaluate(({ model, effort }) => {
		let currentModel = '';
		let rowIdx = 0;
		for (const tr of document.querySelectorAll('.sb-matrix tbody tr')) {
			if (tr.classList.contains('sb-fam')) continue;
			if (tr.classList.contains('sb-mod')) {
				currentModel = tr.textContent.trim();
				continue;
			}
			if (!tr.matches('tr[data-row]')) continue;
			const text = tr.querySelector('td .t')?.textContent.replace(/\s+/g, ' ').trim() ?? '';
			const isSub = tr.classList.contains('sub');
			const rowModel = isSub ? currentModel : text.split(' · ')[0].trim();
			const rowEffort = isSub ? text : (text.split(' · ')[1] ?? '').trim();
			if (rowModel === model && (!effort || rowEffort === effort)) return rowIdx;
			rowIdx += 1;
		}
		return -1;
	}, { model, effort });
	await t.check(`found matrix row ${model}${effort ? ` · ${effort}` : ''}`, index >= 0, 'not found in .sb-matrix', { hard: true });
	return t.page.locator('.sb-matrix tbody tr[data-row]').nth(index);
}

/** Locates a phone model card by model name and optional effort, whether grouped (.sbm-mod + .sub) or flat. */
async function findModelCard(t, model, effort = null) {
	const index = await t.page.evaluate(({ model, effort }) => {
		let currentModel = '';
		let cardIdx = 0;
		for (const el of document.querySelectorAll('.sb-models > *')) {
			if (el.classList.contains('sbm-fam')) continue;
			if (el.classList.contains('sbm-mod')) {
				currentModel = el.textContent.trim();
				continue;
			}
			if (!el.classList.contains('sbm')) continue;
			const text = el.querySelector('.sbm-head .t')?.textContent.replace(/\s+/g, ' ').trim() ?? '';
			const isSub = el.classList.contains('sub');
			const cardModel = isSub ? currentModel : text.split(' · ')[0].trim();
			const cardEffort = isSub ? text : (text.split(' · ')[1] ?? '').trim();
			if (cardModel === model && (!effort || cardEffort === effort)) return cardIdx;
			cardIdx += 1;
		}
		return -1;
	}, { model, effort });
	await t.check(`found model card ${model}${effort ? ` · ${effort}` : ''}`, index >= 0, 'not found in .sb-models', { hard: true });
	return t.page.locator('.sb-models .sbm').nth(index);
}

export const tests = {
	async 'scoreboard disclosures stay open through a refresh'(t) {
		await t.viewport(1440, 900);
		await t.app.signIn();
		let view = { ...fixture('scoreboard-view.json'), byModel: fixture('scoreboard-by-model.json') };
		await t.page.route((u) => new URL(u).pathname === '/api/scoreboard', (r) => r.fulfill({ json: view }));
		await t.goto('/app/scoreboard', { settleMs: 300 });
		await t.page.locator('.sb-unscored summary').click();
		const how = t.page.getByRole('button', { name: 'How verdicts work' });
		const runs = t.page.getByRole('button', { name: 'Latest runs of this model and effort' });
		await how.click();
		await runs.click();
		view = structuredClone(view);
		view.unscored.total += 1;
		view.unscored.noModel += 1;
		for (const v of view.byModel.views) for (const m of v.models) m.sheetHead = 'New reading after refresh';
		await t.page.evaluate(() => window.dispatchEvent(new Event('online')));
		await t.page.waitForFunction(() => /^49\s+runs/.test(document.querySelector('.sb-unscored summary')?.textContent || ''));
		await t.check('unscored reasons stay open', (await listState(t)).open);
		await t.equal('the verdict explanation stays open', await how.getAttribute('aria-expanded'), 'true');
		await t.check('the latest-run list stays open', await t.page.locator('.sb-stack .plate.only-wide .sb-how').count() > 0);
	},

	// Against the real server's view, which has no byModel yet: an honest line, nothing guessed.
	async 'scoreboard without the by-model view'(t) {
		await t.viewport(1440, 900);
		await t.app.signIn();
		// Remove the projection in the fixture to exercise the page's unavailable state.
		await t.page.route((u) => new URL(u).pathname === '/api/scoreboard', async (r) => {
			const response = await r.fetch();
			const json = await response.json();
			delete json.byModel;
			await r.fulfill({ response, json });
		});
		await t.goto('/app/scoreboard', { settleMs: 300 });
		await t.page.waitForSelector('.sb-unavail');
		await t.text('.sb-unavail', /isn't available from this server yet/);
		await t.count('.picks, .sb-matrix', 0);
		await t.audit('scoreboard unavailable');
	},

	// No stubs: the Rust service ingests the kit's fixture runs and catalog and serves the page.
	async 'scoreboard end to end on the server'(t) {
		await t.viewport(1440, 900);
		await t.app.signIn();
		// The owned ingest is a background pass: the page's first read may come before it lands, so wait for the data.
		await t.until('the server answers with the fixture runs', async () => {
			const r = await fetch('/api/scoreboard', { credentials: 'same-origin' });
			if (!r.ok) return false;
			const view = await r.json();
			return Array.isArray(view.uses) && view.uses.length > 0 && (view.history?.runs ?? 0) > 0;
		}, null, { timeout: 60000 });
		await t.goto('/app/scoreboard', { settleMs: 300 });
		await t.page.waitForSelector('.picks');
		await t.count('.sb-unavail', 0);
		await t.audit('scoreboard end to end 1440');
		const result = await t.page.evaluate(async () => {
			const response = await fetch('/api/scoreboard', { cache: 'reload' });
			const body = await response.json();
			return {
				status: response.status,
				view: response.headers.get('x-aac-view'),
				runsSourceState: body.sources?.[0]?.state ?? null,
			};
		});
		await t.check('Rust served the Scoreboard view', result.status === 200 && result.view === 'scoreboard@1', JSON.stringify(result));
		await t.equal('untraced damaged file keeps runs source unreadable', result.runsSourceState, 'unreadable');
		await t.count('.sb-matrix .sb-src-state', 0);
	},

	async 'scoreboard desktop'(t) {
		await t.viewport(1440, 900);
		await openBoard(t);
		// Select explicitly: the page remembers the last view across visits.
		await t.page.click('.seg button >> text=Our pipeline');
		await t.page.waitForSelector('.seg button[aria-selected="true"]:has-text("Our pipeline")');
		// f071ed486 regenerated the golden from the builder (no Review job); a8fa9814e
		// excludes rows below the review bar. 822a060e9 updated the Rust fixture test;
		// this browser expectation must follow the same three jobs and seven models.
		await t.count('.pick', 3);
		await t.count('.sb-matrix tbody tr', 7);
		await t.text('.page-title', 'Model Scoreboard');
		await t.check('the switch shares the title line', async () =>
			t.page.evaluate(() => {
				const a = document.querySelector('.page-title').getBoundingClientRect();
				const b = document.querySelector('.sb-title .seg').getBoundingClientRect();
				return a.bottom > b.top && b.bottom > a.top;
			})
		);
		await t.check('no "Verdicts for" label', async () => t.page.evaluate(() => !/Verdicts for/.test(document.querySelector('.sb-head').textContent)));
		await t.text('.sb-matrix tbody tr:first-child', /Recommended/);
		await t.text('.detail-grid', /likely between 69% and 100%/);
		await t.audit('scoreboard 1440');
		await t.page.click('.seg button >> text=Puppet Master users');
		await t.page.waitForSelector('.seg button[aria-selected="true"]:has-text("Puppet Master users")');
		await t.count('.pick', 3);
		await t.count('.sb-matrix tbody tr', 7);
		await t.page.waitForFunction(() => /Recommended/.test(document.querySelector('.sb-matrix tbody')?.textContent || ''));
		await t.page.click('.sb-matrix tbody tr:nth-child(2)');
		await t.count('.sb-matrix tbody tr.sel', 1);
		await t.shot('scoreboard-desktop', 'Scoreboard at 1440 px: picks, matrix by model and effort, the selected model report');
	},

	async 'scoreboard layout in each format'(t) {
		for (const f of FORMATS) {
			await t.newContext({ viewport: { width: f.w, height: f.h }, isMobile: f.mobile, hasTouch: f.mobile, deviceScaleFactor: 1 });
			await openBoard(t, `?safe=${f.safe}`);
			await t.audit(`${f.name} ${f.w}x${f.h}`);
			await t.check(`${f.name}: no sideways scroll`, await t.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1));
			await t.check(`${f.name}: the switch is on the title line`, await t.page.evaluate(() => {
				const title = document.querySelector('.page-title');
				const seg = document.querySelector('.sb-title .seg').getBoundingClientRect();
				const head = document.querySelector('.sb-head').getBoundingClientRect();
				if (getComputedStyle(title).display === 'none') return seg.top - head.top < 12;
				const a = title.getBoundingClientRect();
				return a.bottom > seg.top && seg.bottom > a.top;
			}));
			await t.check(`${f.name}: verdict notes break only between their parts`, await t.page.evaluate(() =>
				[...document.querySelectorAll('.vsub .nw')].every((n) => n.getBoundingClientRect().height < 24)
			));
		}
	},

	async 'scoreboard v2: grouped by family, sorted and filtered'(t) {
		await t.viewport(1440, 900);
		const asked = [];
		await t.app.signIn();
		const view = withGroups({ ...fixture('scoreboard-view.json'), byModel: fixture('scoreboard-by-model.json') });
		await t.page.route((u) => new URL(u).pathname === '/api/scoreboard', (r) => {
			asked.push(new URL(r.request().url()).search);
			return r.fulfill({ json: view });
		});
		await t.page.evaluate(() => { try { localStorage.removeItem('aac.scoreboard.sort.v1'); localStorage.removeItem('aac.scoreboard.group.v1'); } catch {} });
		await t.goto('/app/scoreboard', { settleMs: 300 });
		await t.page.waitForSelector('.sb-matrix tr.sb-fam');
		await t.page.click('.seg button >> text=Our pipeline');
		await t.equal('families in order, each model once, its efforts together in order', await matrixLines(t), [
			// Sonnet and Haiku tie on verdicts; the one with more runs (Haiku, 5) comes first.
			'# Anthropic · Claude', '= Opus 5.5', '  high', '  xhigh', 'Haiku 5.5 · effort unknown', 'Sonnet 5.5 · effort unknown',
			'# OpenAI · GPT, Codex', '= Sol 6.1', '  medium', '  high',
			'# Z.ai · GLM', 'GLM 5.3 · max',
		]);
		await t.text('.sbt-kept', '3,236 runs kept');
		await t.text('.sb-matrix tbody', /90%/);
		await t.audit('scoreboard v2 grouped 1440');
		await t.shot('scoreboard-v2-grouped', 'Scoreboard v2 at 1440 px: families, models and their efforts');
		// Ungrouped, by runs: every row, most runs first.
		await t.page.uncheck('.sbt-check input');
		await t.count('.sb-matrix tbody tr.sb-fam', 0);
		await t.count('.sb-matrix tbody tr[data-row]', 7);
		await t.page.selectOption('.sbt select[aria-label="Sort models by"]', 'runs');
		await t.equal('by runs', (await matrixLines(t)).slice(0, 2), ['Sol 6.1 · high', 'Opus 5.5 · xhigh']);
		await t.page.selectOption('.sbt select[aria-label="Sort models by"]', 'cost');
		await t.equal('cost: the only known one first', (await matrixLines(t))[0], 'GLM 5.3 · max');
		await t.page.selectOption('.sbt select[aria-label="Sort models by"]', 'recent');
		await t.equal('recent: newest run first', (await matrixLines(t))[0], 'Sol 6.1 · high');
		// Filters on the page: family, then effort.
		await t.page.check('.sbt-check input');
		await t.page.click('.sbt-more');
		await t.page.selectOption('.sb-filters .sbt:has-text("Family") select', 'openai');
		await t.equal('only the family', await matrixLines(t), ['# OpenAI · GPT, Codex', '= Sol 6.1', '  medium', '  high']);
		await t.text('.sbt-more .sbt-n', '1');
		await t.page.selectOption('.sb-filters .sbt:has-text("Effort") select', 'high');
		await t.equal('family and effort', await matrixLines(t), ['# OpenAI · GPT, Codex', 'Sol 6.1 · high']);
		// Filters on the server: each change reads again with its query string.
		await t.page.selectOption('.sbt select[aria-label="Runs ended"]', '7');
		await t.page.selectOption('.sb-filters .sbt:has-text("Task") select', 'build');
		await t.page.selectOption('.sb-filters .sbt:has-text("Runs") select', 'real');
		await t.page.waitForTimeout(600);
		await t.check('the last read carries the dates, task and source', /from=\d{4}-\d{2}-\d{2}/.test(asked.at(-1)) && /taskType=build/.test(asked.at(-1)) && /source=real/.test(asked.at(-1)));
		await t.page.click('.sbt-clear');
		await t.page.waitForTimeout(600);
		await t.equal('cleared: every run again', asked.at(-1), '');
		await t.count('.sb-matrix tbody tr[data-row]', 7);
	},

	async 'scoreboard v2: phone and Duo keep the controls compact'(t) {
		for (const f of FORMATS.filter((x) => x.mobile)) {
			await t.newContext({ viewport: { width: f.w, height: f.h }, isMobile: true, hasTouch: true, deviceScaleFactor: 1 });
			await openBoard(t, `?safe=${f.safe}`, withGroups);
			await t.page.click('.sbt-more');
			await t.audit(`v2 ${f.name} ${f.w}x${f.h}`);
			await t.check(`${f.name}: no sideways scroll`, await t.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1));
			await t.check(`${f.name}: each control and its label stay on one line`, await t.page.evaluate(() =>
				[...document.querySelectorAll('.sb-tools > *, .sb-filters .sbt')].every((n) => n.getBoundingClientRect().height <= 34)
			));
			const list = await t.page.evaluate(() => getComputedStyle(document.querySelector('.sb-models')).display !== 'none');
			if (list) {
				await t.check(`${f.name}: a family line is one line`, await t.page.evaluate(() =>
					// The visible label (long or short) holds one line of 12.5 px text.
					[...document.querySelectorAll('.sbm-fam')].every((n) => {
						const label = [...n.querySelectorAll('span')].find((s) => getComputedStyle(s).display !== 'none');
						return label && label.getBoundingClientRect().height < 24;
					})
				));
				await t.check(`${f.name}: a model card's name and its runs share a line`, await t.page.evaluate(() =>
					[...document.querySelectorAll('.sbm-head')].every((n) => n.getBoundingClientRect().height < 44)
				));
			}
			await t.shot(`scoreboard-v2-${f.name}`, `Scoreboard v2 ${f.name}: grouped list, compact controls`);
		}
	},

	// Owner 2026-11-13: runs the server read but could not score are named under the head, never hidden.
	async 'scoreboard runs not scored'(t) {
		await t.viewport(1440, 900);
		await openBoard(t);
		await t.equal('the note names every reason with its runs', await lineText(t), UNSCORED_LINE);
		await t.check('the note sits under the head', await t.page.evaluate(() => {
			const note = document.querySelector('.sb-unscored');
			const sub = document.querySelector('.sb-head .page-sub').getBoundingClientRect();
			return document.querySelector('.sb-head').contains(note) && note.getBoundingClientRect().top >= sub.bottom - 1;
		}));
		await t.check('the note is one line on a desktop', await t.page.evaluate(() => {
			const note = document.querySelector('.sb-unscored');
			return note.getBoundingClientRect().height < parseFloat(getComputedStyle(note).lineHeight) * 1.5;
		}));
		await t.check('the line is a control at least 24 px tall', await t.page.evaluate(() => document.querySelector('.sb-unscored summary').getBoundingClientRect().height >= 24));
		await t.check('the note carries no state colour', await t.page.evaluate(() => {
			const probe = document.createElement('span');
			document.body.append(probe);
			const tone = (v) => { probe.style.color = `var(${v})`; return getComputedStyle(probe).color; };
			const [ink3, ink2] = [tone('--ink-3'), tone('--ink-2')];
			probe.remove();
			return getComputedStyle(document.querySelector('.sb-unscored summary')).color === ink3 && getComputedStyle(document.querySelector('.sb-unscored summary b')).color === ink2;
		}));
		await t.equal('the list is closed at first', (await listState(t)).shown, false);
		await t.audit('scoreboard runs not scored');
		const before = await stackTop(t);
		// The hover preview is for devices that hover (a phone's tap would leave a sticky :hover behind). Headless
		// Chrome answers (hover: none), so the check takes the shipped rule out of its media block, as it is, to
		// exercise it; it first asserts the rule is there and gated.
		const gate = await t.page.evaluate(() => {
			for (const sheet of document.styleSheets) {
				let rules;
				try { rules = sheet.cssRules; } catch { continue; }
				for (const rule of rules) {
					if (!(rule instanceof CSSMediaRule) || rule.conditionText.replace(/\s/g, '') !== '(hover:hover)') continue;
					for (const inner of rule.cssRules) {
						if (inner.selectorText !== '.sb-unscored:hover > details:not([open]) + .sbu-list') continue;
						const headless = !matchMedia('(hover: hover)').matches;
						if (headless) sheet.insertRule(inner.cssText, sheet.cssRules.length);
						return { headless };
					}
				}
			}
			return null;
		});
		await t.check('the hover preview is gated to devices that hover', gate !== null);
		// A mouse hover shows the list floating under the line, over the page; it goes when the pointer leaves.
		const box = await t.page.locator('.sb-unscored summary').boundingBox();
		await t.page.mouse.move(box.x + 20, box.y + box.height / 2);
		await t.until('a hover shows the list', () => document.querySelector('.sbu-list').innerText.includes('48 runs and run files not scored'), null, { timeout: 3000 });
		let list = await listState(t);
		await t.check('the hovered list floats and moves nothing', list.floating && (await stackTop(t)) === before);
		await t.check('the hovered list hangs under the line, inside the window', list.top >= box.y + box.height - 8 && list.top - (box.y + box.height) < 16 && list.right <= 1440);
		await t.text('.sbu-list .sbu-head', '48 runs and run files not scored');
		const lines = (sel) => t.page.$$eval(sel, (l) => l.map((e) => e.textContent.trim()));
		const why = await lines('.sbu-list .sbu-why');
		await t.equal('five reasons, each with its runs', why.map((w) => w.split(' · ')[0]), ['Unreadable: 4 runs', 'Unknown model: 12 runs', 'Unknown task type: 3 runs', 'No task type: 23 runs', 'No model: 6 runs']);
		await t.equal('the unknown ids with their runs', await lines('.sbu-list .sbu-id'), [
			'example-vendor/example-model-9-preview7 runs',
			'builtin:example-coding-plan\\Example-4.23 runs',
		]);
		await t.text('.sbu-list .sbu-more', '2 more runs under other ids.');
		// The pointer may move onto the list without it going.
		const hovered = await t.page.locator('.sbu-list').boundingBox();
		await t.page.mouse.move(hovered.x + 10, hovered.y + hovered.height - 10, { steps: 4 });
		await t.equal('the list stays under the pointer', (await listState(t)).shown, true);
		await t.shot('scoreboard-unscored-desktop', 'runs not scored at 1440 px: the line under the head and its list on a hover');
		await t.page.mouse.move(box.x + box.width / 2, 880);
		await t.until('the list goes when the pointer leaves', () => getComputedStyle(document.querySelector('.sbu-list')).display === 'none', null, { timeout: 3000 });
		// A click keeps it open, in the flow under the line, after the pointer leaves; another click closes it.
		await t.page.click('.sb-unscored summary');
		await t.page.mouse.move(box.x + box.width / 2, 880);
		list = await listState(t);
		await t.check('a click keeps the list open in the flow', list.open && list.shown && !list.floating && (await stackTop(t)) > before);
		await t.page.click('.sb-unscored summary');
		await t.equal('another click closes it', (await listState(t)).open, false);
		await t.page.mouse.move(box.x + box.width / 2, 880);
		await t.until('closed, it goes when the pointer leaves', () => getComputedStyle(document.querySelector('.sbu-list')).display === 'none', null, { timeout: 3000 });
		// The keyboard opens it too.
		await t.page.focus('.sb-unscored summary');
		await t.page.keyboard.press('Enter');
		await t.equal('Enter opens it', (await listState(t)).open, true);
		await t.page.keyboard.press('Enter');

		// None not scored, or an older server without the field: no line at all.
		for (const [name, change] of [
			['none not scored', (v) => ({ ...v, unscored: { total: 0, noModel: 0, noTaskType: 0, unknownModel: 0, unknownModels: [], examples: [] } })],
			['no unscored field', (v) => { const { unscored, ...rest } = v; return rest; }],
		]) {
			await t.newContext({ viewport: { width: 1440, height: 900 } });
			await openBoard(t, '', change);
			await t.check(`${name}: no line under the head`, (await lineText(t)) === null);
			await t.count('.sb-unscored', 0);
		}
	},

	// Review 1, M3: the chevron never stands alone on a line. The reviewer's sweep: the note's box from 120 to 520 px,
	// at the page's own size and at 13 px, with the fixture's words and with the live share's words of that day.
	async 'scoreboard runs not scored: the chevron never stands alone'(t) {
		const texts = [
			['fixture', (v) => v],
			['share 2026-11-13', (v) => ({ ...v, unscored: { total: 46, unreadable: 0, noModel: 11, noTaskType: 35, unknownModel: 0, unknownTaskType: 0, unknownModels: [], examples: [] } })],
			['share with refusals', (v) => ({ ...v, unscored: { total: 752, unreadable: 706, noModel: 11, noTaskType: 35, unknownModel: 0, unknownTaskType: 0, unknownModels: [], examples: [] } })],
			['share with scan limit', (v) => ({ ...v, unscored: { total: 1250, scanLimit: 498, unreadable: 706, noModel: 11, noTaskType: 35, unknownModel: 0, unknownTaskType: 0, unknownModels: [], examples: [] } })],
		];
		for (const [name, change] of texts) {
			await t.newContext({ viewport: { width: 1440, height: 900 } });
			await openBoard(t, '', change);
			const sweep = await t.page.evaluate(() => {
				const note = document.querySelector('.sb-unscored');
				const chev = note.querySelector('.chev');
				const tail = note.querySelector('summary .nw');
				const bad = [];
				for (const size of ['', '13px']) {
					note.style.fontSize = size;
					for (let w = 120; w <= 520; w++) {
						note.style.width = `${w}px`;
						const words = tail.getClientRects();
						const c = chev.getBoundingClientRect();
						const w0 = words[words.length - 1];
						const alone = words.length !== 1 || Math.abs(c.top + c.height / 2 - (w0.top + w0.height / 2)) > w0.height / 2;
						if (alone) bad.push(`${size || 'own'}@${w}`);
					}
				}
				note.style.fontSize = '';
				note.style.width = '';
				return { bad: bad.slice(0, 12), count: bad.length };
			});
			await t.check(`${name}: the chevron stays with the last words at every width from 120 to 520 px`, sweep.count === 0, `alone at ${sweep.bad.join(', ')}${sweep.count > 12 ? ' ...' : ''}`);
		}
	},

	async 'scoreboard runs not scored in each format'(t) {
		for (const f of FORMATS) {
			await t.newContext({ viewport: { width: f.w, height: f.h }, isMobile: f.mobile, hasTouch: f.mobile, deviceScaleFactor: 1 });
			await openBoard(t, `?safe=${f.safe}`);
			await t.equal(`${f.name}: the line`, await lineText(t), UNSCORED_LINE);
			const shape = await t.page.evaluate(() => {
				const summary = document.querySelector('.sb-unscored summary');
				const note = document.querySelector('.sb-unscored');
				const lh = parseFloat(getComputedStyle(note).lineHeight);
				// Each count (b) and its words (the span after it) sit on one line: one box each, at one height.
				const whole = [...summary.querySelectorAll('b')].every((b) => {
					const words = b.nextElementSibling.getClientRects();
					return b.getClientRects().length === 1 && words.length === 1 && Math.abs(words[0].top - b.getClientRects()[0].top) < 2;
				});
				const head = document.querySelector('.sb-head').getBoundingClientRect();
				const n = note.getBoundingClientRect();
				return { lines: Math.round(n.height / lh), whole, inside: n.left >= head.left - 1 && n.right <= head.right + 1, h: n.height };
			});
			await t.check(`${f.name}: each count stays with its words`, shape.whole);
			await t.check(`${f.name}: two lines at most`, shape.lines <= 2, `${shape.lines} lines (${shape.h} px)`);
			await t.check(`${f.name}: inside the head`, shape.inside);
			await t.audit(`${f.name} runs not scored`);
			// A tap opens the list in the flow under the line, inside the content; another tap closes it.
			await t.page.click('.sb-unscored summary');
			const list = await listState(t);
			const content = await t.page.evaluate(() => {
				const r = document.querySelector('.sb-head').getBoundingClientRect();
				return { left: r.left, right: r.right };
			});
			await t.check(`${f.name}: a tap opens the list in the flow`, list.open && list.shown && !list.floating);
			const lineBottom = await t.page.evaluate(() => document.querySelector('.sb-unscored > details').getBoundingClientRect().bottom);
			await t.check(`${f.name}: the open list sits under the line, not beside it`, list.top >= lineBottom - 1, `list top ${Math.round(list.top)}, line bottom ${Math.round(lineBottom)}`);
			await t.check(`${f.name}: the open list stays inside the content`, list.left >= content.left - 1 && list.right <= content.right + 1, `${Math.round(list.left)}-${Math.round(list.right)} in ${Math.round(content.left)}-${Math.round(content.right)}`);
			await t.check(`${f.name}: no sideways scroll with it open`, await t.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1));
			await t.count('.sbu-list .sbu-id', 2);
			await t.text('.sbu-list .sbu-why', /^Unreadable: 4 runs · /);
			if (f.name === 'iphone' || f.name === 'duo-landscape') await t.shot(`scoreboard-unscored-${f.name}`, `runs not scored on ${f.name} (${f.w}x${f.h}): the list open under the line`);
			await t.page.click('.sb-unscored summary');
			await t.equal(`${f.name}: another tap closes it`, (await listState(t)).shown, false);
		}
	},

	async 'scoreboard phone sheet'(t) {
		await t.newContext(PHONE);
		await openBoard(t);
		await t.audit('scoreboard phone');
		await t.page.click('.sbm >> nth=0');
		await t.page.waitForSelector('.sheet .job');
		await t.text('.sheet .sheet-title', /Opus 5\.5/);
		await t.shot('scoreboard-phone-sheet', 'a model report in a sheet on a 402 px phone');
		await t.page.click('.sheet-close');
		await t.count('.sheet', 0);
	},

	// Review c4b4bc96 L1/L3/L5: the open sheet follows a refresh without being redrawn from scratch, its close button
	// sits above the drag zone, and a drag of the grabber closes it (a short one springs back).
	async 'scoreboard phone sheet follows a refresh and closes on a drag'(t) {
		await t.newContext(PHONE);
		await t.app.signIn();
		let view = { ...fixture('scoreboard-view.json'), byModel: fixture('scoreboard-by-model.json') };
		await t.page.route((u) => new URL(u).pathname === '/api/scoreboard', (r) => r.fulfill({ json: view }));
		await t.goto('/app/scoreboard', { settleMs: 300 });
		await t.page.waitForSelector('.picks');
		await t.page.click('.sbm >> nth=0');
		await t.page.waitForSelector('.sheet .job');
		await t.page.click('.sheet .sb-sheet-runs .disclosure');
		await t.page.waitForSelector('.sheet ul.sb-how li, .sheet p.sb-how');
		await t.page.locator('.sheet').evaluate((el) => { el.dataset.kitMark = 'kept'; });
		const newer = structuredClone(view);
		for (const v of newer.byModel.views) for (const m of v.models) if (m.key === view.byModel.views[0].models[0].key) m.sheetHead = 'Claude Code · 29 runs · 9 blind reviews';
		view = newer;
		await t.page.evaluate(() => window.dispatchEvent(new Event('online')));
		await t.page.waitForFunction(() => /29 runs/.test(document.querySelector('.sheet .sheet-title')?.textContent || ''), null, { timeout: 10000 });
		await t.equal('the sheet was not mounted again', await t.page.locator('.sheet').getAttribute('data-kit-mark'), 'kept');
		await t.equal('its runs stay open', await t.page.locator('.sheet .sb-sheet-runs .disclosure').getAttribute('aria-expanded'), 'true');
		const closeHit = await t.page.locator('.sheet-close').evaluate((b) => {
			const r = b.getBoundingClientRect();
			return b.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
		});
		await t.check('the close button is above the drag zone', closeHit);
		const grab = await t.page.locator('.sheet .grabber-zone').boundingBox();
		const x = grab.x + grab.width / 2;
		const y = grab.y + grab.height / 2;
		const drag = async (dy) => {
			await t.page.mouse.move(x, y);
			await t.page.mouse.down();
			for (let i = 1; i <= 10; i++) { await t.page.mouse.move(x, y + (dy * i) / 10); await t.page.waitForTimeout(30); }
			await t.page.mouse.up();
		};
		await drag(16);
		await t.page.waitForTimeout(300);
		await t.count('.sheet', 1);
		await t.equal('a short drag springs back', await t.page.locator('.sheet').evaluate((el) => el.style.transform), '');
		await drag(160);
		await t.count('.sheet', 0);
	},

	async 'scoreboard row source-health chip traces only the failing run file using server output'(t) {
		// The WorkNode build run's own file fails on the live server: the model heading and that job carry it.
		await withUnreadableRun(t, 'vm.scoreboard-lead--WN-1', async (view, failedAt) => {
			await t.equal('runs source is unreadable', view.sources[0].state, 'unreadable');
			const pipelineModels = view.byModel.views[0].models;
			const taggedModels = pipelineModels.filter((m) => m.sourceState !== undefined);
			await t.equal('server output tags only the single traced model row', taggedModels.map((m) => m.key), [OPUS_XHIGH]);
			await t.check('traced row carries the failure time, not the fixture scan', Date.parse(taggedModels[0].asOf) >= failedAt - 2000 && taggedModels[0].ageSeconds >= 0, JSON.stringify({ asOf: taggedModels[0].asOf, ageSeconds: taggedModels[0].ageSeconds, failedAt: new Date(failedAt).toISOString() }));

			const serveReal = async () => {
				await t.app.signIn();
				await t.page.evaluate(() => {
					try {
						localStorage.removeItem('aac.scoreboard.sort.v1');
						localStorage.removeItem('aac.scoreboard.group.v1');
					} catch {}
				});
				// The page renders the live server's own answer captured above (it carries the failure).
				await t.page.route((u) => new URL(u).pathname === '/api/scoreboard', (r) => r.fulfill({ json: view }));
			};

			await t.viewport(1440, 900);
			await serveReal();
			await t.goto('/app/scoreboard', { settleMs: 300 });
			await t.page.waitForSelector('.picks');
			await t.page.click('.seg button >> nth=0');
			await t.page.waitForSelector('.seg button[aria-selected="true"]:has-text("Our pipeline")');
			await t.equal('page is not marked stale when the fetch succeeded', await t.page.locator('.page').getAttribute('data-stale'), null);
			await t.count('.sb-matrix .sb-src-state', 1);
			const opusRow = await findMatrixRow(t, 'Opus 5.5', 'xhigh');
			await t.text(opusRow.locator('.v-rec').first(), 'Recommended');
			await t.equal('desktop shows the tag once per traced row, not in every job column', await opusRow.locator('.sb-src-state').count(), 1);
			await t.text(opusRow.locator('.sb-src-state').first(), CACHED_CHIP);
			await t.equal('row chip carries the source state', await opusRow.locator('.sb-src-state').first().getAttribute('data-source-state'), 'unreadable');
			const opusHighRow = await findMatrixRow(t, 'Opus 5.5', 'high');
			await t.equal('sibling effort of the same model renders no source chip', await opusHighRow.locator('.sb-src-state').count(), 0);
			const solRow = await findMatrixRow(t, 'Sol 6.1', 'high');
			await t.equal('unrelated model row renders no source chip', await solRow.locator('.sb-src-state').count(), 0);
			const glmRow = await findMatrixRow(t, 'GLM 5.3');
			await t.equal('second unrelated row renders no source chip', await glmRow.locator('.sb-src-state').count(), 0);
			await opusRow.click();
			await t.equal('the model heading carries the aggregate chip', await t.page.locator('.plate-head .sb-src-state').count(), 1);
			await t.text('.plate-head .sb-src-state', CACHED_CHIP);
			await t.count('.detail-grid .sb-src-state', 1);
			await t.text('.detail-grid .job h3:has-text("WorkNode build") .sb-src-state', CACHED_CHIP);
			await t.audit('scoreboard row source health 1440');
			await t.shot('scoreboard-traced-row-desktop', 'Scoreboard at 1440 px from server output: only the traced Opus 5.5 xhigh row carries the Cached chip');

			for (const f of FORMATS.filter((x) => ['iphone', 'duo-folded', 'duo-open-upright'].includes(x.name))) {
				await t.newContext({ viewport: { width: f.w, height: f.h }, isMobile: true, hasTouch: true, deviceScaleFactor: 1 });
				await serveReal();
				await t.goto(`/app/scoreboard?safe=${f.safe}`, { settleMs: 300 });
				await t.page.waitForSelector('.picks');
				await t.page.click('.seg button >> nth=0');
				await t.page.waitForSelector('.seg button[aria-selected="true"]:has-text("Our pipeline")');
				await t.equal(`${f.name}: the card heading and the failing job carry one chip each`, await t.page.locator('.sb-models .sb-src-state').count(), 2);
				const opusCard = await findModelCard(t, 'Opus 5.5', 'xhigh');
				await t.text(opusCard.locator('.v-rec').first(), 'Recommended');
				await t.text(opusCard.locator('.sbm-head .sb-src-state'), CACHED_CHIP);
				await t.equal(`${f.name}: the card heading carries the model-wide chip`, await opusCard.locator('.sbm-head .sb-src-state').count(), 1);
				await t.equal(`${f.name}: the failing job carries its own chip`, await opusCard.locator('.sbm-jobs .sb-src-state').count(), 1);
				await t.text(opusCard.locator('.sbm-job:has-text("WorkNode build") .sb-src-state'), CACHED_CHIP);
				const solCard = await findModelCard(t, 'Sol 6.1', 'high');
				await t.equal(`${f.name}: healthy card renders no source chip`, await solCard.locator('.sb-src-state').count(), 0);
				await t.check(`${f.name}: source chip stays single-line and unclipped`, await t.page.evaluate(() => {
					const chips = [...document.querySelectorAll('.sb-models .sb-src-state')];
					return chips.length === 2 && chips.every((el) => {
						const r = el.getBoundingClientRect();
						return el.getClientRects().length === 1 && r.height < 24 && r.right <= innerWidth + 1 && el.scrollWidth <= el.clientWidth + 1;
					});
				}));
				await t.check(`${f.name}: no sideways scroll`, await t.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1));
				await t.audit(`scoreboard row source health ${f.name}`);
				if (f.name === 'iphone') {
					await t.shot('scoreboard-traced-row-iphone', 'Scoreboard on 402 px iPhone from server output: only Opus 5.5 xhigh WorkNode build carries the Cached chip');
					await opusCard.click();
					await t.page.waitForSelector('.sheet .job');
					await t.count('.sheet .sb-src-state', 2);
					await t.text('.sheet .sheet-title .sb-src-state', CACHED_CHIP);
					await t.equal('the sheet title carries the model-wide chip', await t.page.locator('.sheet .sheet-title .sb-src-state').count(), 1);
					await t.text('.sheet .job h3:has-text("WorkNode build") .sb-src-state', CACHED_CHIP);
					await t.check('phone sheet source chip stays single-line and inside the sheet', await t.page.evaluate(() => {
						const sheet = document.querySelector('.sheet').getBoundingClientRect();
						const chips = [...document.querySelectorAll('.sheet .sb-src-state')];
						return chips.length === 2 && chips.every((el) => {
							const r = el.getBoundingClientRect();
							return el.getClientRects().length === 1 && r.height < 24 && r.right <= sheet.right + 1 && el.scrollWidth <= el.clientWidth + 1;
						});
					}));
					await t.page.click('.sheet-close');
				}
			}
		});
	},

	// Review M4's aggregate-only case (2026-11-23): the kept Scout 1.0 benchmark file failed, so the
	// model is unhealthy while every displayed job's own evidence is healthy. Only the model heading
	// may carry the chip; the old first-cell fallback put it beside a healthy WorkNode build.
	async 'scoreboard aggregate health stays in the model heading above healthy jobs'(t) {
		// The kept Scout 1.0 benchmark file (an older process version of the same Opus 5.5 xhigh row) fails on the
		// live server: the model-wide health is unreadable while every displayed job's own evidence is healthy.
		await withUnreadableRun(t, 'windows.scoreboard-bench--bench-opus-v1-1', async (view, failedAt) => {
			const opus = opusXhigh(view);
			await t.equal('the aggregate failure is on the model row', opus.sourceState, 'unreadable');
			await t.check('its time is the failure time', Date.parse(opus.asOf) >= failedAt - 2000 && opus.ageSeconds >= 0, JSON.stringify({ asOf: opus.asOf, ageSeconds: opus.ageSeconds }));
			const taggedCells = Object.values(opus.cells).filter((c) => c && c.sourceState !== undefined);
			await t.equal('no displayed job cell carries the aggregate chip', taggedCells.length, 0);
			const taggedReports = opus.report.filter((r) => r.sourceState !== undefined);
			await t.equal('no job report carries it either', taggedReports.length, 0);
			const serve = async () => {
				await t.app.signIn();
				await t.page.evaluate(() => {
					try {
						localStorage.removeItem('aac.scoreboard.sort.v1');
						localStorage.removeItem('aac.scoreboard.group.v1');
					} catch {}
				});
				// The page renders the live server's own answer captured above (it carries the failure).
				await t.page.route((u) => new URL(u).pathname === '/api/scoreboard', (r) => r.fulfill({ json: view }));
			};
			await t.viewport(1440, 900);
			await serve();
			await t.goto('/app/scoreboard', { settleMs: 300 });
			await t.page.waitForSelector('.picks');
			await t.page.click('.seg button >> nth=0');
			await t.page.waitForSelector('.seg button[aria-selected="true"]:has-text("Our pipeline")');
			const opusRow = await findMatrixRow(t, 'Opus 5.5', 'xhigh');
			await t.text(opusRow.locator('.sb-src-state').first(), CACHED_CHIP);
			await t.equal('the model row name carries the aggregate chip', await opusRow.locator('.sb-src-state').count(), 1);
			await opusRow.click();
			await t.equal('the desktop detail jobs stay clear', await t.page.locator('.detail-grid .sb-src-state').count(), 0);
			await t.text('.plate-head .sb-src-state', CACHED_CHIP);
			await t.audit('scoreboard aggregate-only health 1440');

			await t.newContext({ viewport: { width: 402, height: 812 }, isMobile: true, hasTouch: true, deviceScaleFactor: 1 });
			await serve();
			await t.goto('/app/scoreboard?safe=0,0,34,0', { settleMs: 300 });
			await t.page.waitForSelector('.picks');
			await t.page.click('.seg button >> nth=0');
			await t.page.waitForSelector('.seg button[aria-selected="true"]:has-text("Our pipeline")');
			const card = await findModelCard(t, 'Opus 5.5', 'xhigh');
			await t.text(card.locator('.sbm-head .sb-src-state'), CACHED_CHIP);
			await t.equal('the card heading carries the aggregate chip', await card.locator('.sbm-head .sb-src-state').count(), 1);
			await t.equal('no card job carries it', await card.locator('.sbm-jobs .sb-src-state').count(), 0);
			await card.click();
			await t.page.waitForSelector('.sheet .job');
			await t.text('.sheet .sheet-title .sb-src-state', CACHED_CHIP);
			await t.equal('the sheet title carries it', await t.page.locator('.sheet .sheet-title .sb-src-state').count(), 1);
			await t.equal('no sheet job carries it', await t.page.locator('.sheet .job h3 .sb-src-state').count(), 0);
			await t.page.click('.sheet-close');
		});
	},

	// The owner's label rule (card TL-AR196-BOTHNAMES): a run whose provider names its surface reads
	// "<Provider>, <Model>, <effort>" on one line, provider first. The server orders those words; the page draws the one
	// string and never appends a second effort or repeats the surface line below it.
	async 'a Vibe and a Devin row read provider, then model, then effort'(t) {
		await t.viewport(1440, 900);
		await openBoard(t, '', (view) => {
			const by = view.byModel.views[0];
			const base = by.models[0];
			by.models = [
				{ ...base, key: 'deepseek/deepseek-v4.1-flash|acp|high', model: 'deepseek/deepseek-v4.1-flash', label: 'Mistral Vibe, DeepSeek V4.1 Flash', surfaceLabel: 'Mistral Vibe, DeepSeek V4.1 Flash, high', effort: 'high', effortText: 'high', runtime: 'Mistral Vibe', cells: {}, report: [] },
				{ ...base, key: 'devin/swe-2-1-max|devin|max', model: 'devin/swe-2-1-max', label: 'Devin, SWE-2.1 Max', surfaceLabel: 'Devin, SWE-2.1 Max, max', effort: 'max', effortText: 'max', runtime: 'Devin', cells: {}, report: [] },
			];
			return view;
		});
		await t.page.waitForSelector('.sb-matrix tbody tr[data-row]');
		await t.equal('provider, then model, then effort', (await matrixLines(t)).slice(0, 2), [
			'Mistral Vibe, DeepSeek V4.1 Flash, high',
			'Devin, SWE-2.1 Max, max',
		]);
		await t.equal('one line: no repeated surface line under the name', await t.page.locator('.sb-matrix tbody tr[data-row] .r').count(), 0);
		await t.text('.sb-models', /Devin, SWE-2\.1 Max, max/);
		await t.audit('scoreboard provider-first labels');
	},
};