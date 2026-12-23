import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { notRun } from '../asked.mjs';
import { homeAccounts, homeProfiles } from '../home-fixture.mjs';

const LEPTOS = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../leptos');
const fixture = (name) => JSON.parse(fs.readFileSync(path.join(LEPTOS, 'fixtures', name), 'utf8'));
const DUO_SCREEN = { width: 466, height: 678 };
const DUO_OPEN_SCREEN = { width: 669, height: 951 };

const POSE = {
	iphonePortrait: { name: 'iphone-portrait', w: 402, h: 812, safe: '0,0,34,0', duo: false },
	iphoneLandscape: { name: 'iphone-landscape', w: 874, h: 402, safe: '0,62,21,62', duo: false },
	duoFolded: { name: 'duo-folded', w: 466, h: 678, safe: '0,84,34,0', duo: true },
	duoFoldedSafari: { name: 'duo-folded-safari', w: 382, h: 580, safe: '0,0,0,0', duo: true },
	duoFoldedTurned: { name: 'duo-folded-turned', w: 678, h: 466, safe: '0,84,34,0', duo: true },
	duoFoldedTurnedLeft: { name: 'duo-folded-turned-left', w: 678, h: 466, safe: '0,0,34,84', duo: true },
	duoOpenUpright: { name: 'duo-open-upright', w: 669, h: 869, safe: '0,0,34,0', duo: true },
	duoOpenLandscape: { name: 'duo-open-landscape', w: 951, h: 669, safe: '0,84,34,0', duo: true },
	iphoneShortLandscape: { name: 'iphone-short-landscape', w: 812, h: 375, safe: '0,50,21,50', duo: false },
	iphoneToolbarLandscape: { name: 'iphone-toolbar-landscape', w: 874, h: 353, safe: '0,62,21,62', duo: false },
};

const brokenMarks = (sel) => [...document.querySelectorAll(`${sel} img`)].filter((i) => i.getClientRects().length && (!i.complete || i.naturalWidth === 0)).map((i) => i.getAttribute('src'));

const splitWords = () => {
	const out = [];
	const box = document.querySelector('.sb-matrix');
	const walker = document.createTreeWalker(box, NodeFilter.SHOW_TEXT);
	for (let n = walker.nextNode(); n; n = walker.nextNode()) {
		if (!n.parentElement.getClientRects().length) continue;
		const text = n.textContent;
		for (const m of text.matchAll(/\S+/g)) {
			const range = document.createRange();
			range.setStart(n, m.index);
			range.setEnd(n, m.index + m[0].length);
			const tops = new Set([...range.getClientRects()].filter((r) => r.width > 0).map((r) => Math.round(r.top)));
			if (tops.size > 1) out.push(m[0]);
		}
	}
	return out;
};

async function poseContext(t, p) {
	await t.newContext({
		viewport: { width: p.w, height: p.h }, ...(p.duo ? { screen: DUO_SCREEN } : {}),
		isMobile: true, hasTouch: true, deviceScaleFactor: 1, serviceWorkers: 'block',
	});
}


const JOBS = [
	{ id: 'plan', label: 'Planning wizard' }, { id: 'build', label: 'Build' }, { id: 'fix', label: 'Fix round' },
	{ id: 'tests', label: 'Tests' }, { id: 'research', label: 'Research report' },
];
const cell = (verdict, word, sub) => ({ verdict, word, sub });
const NED = (runs) => cell('not-enough-data', 'Not enough data', [`${runs} runs`, 'needs 5']);
const FEW = (runs) => cell('not-enough-data', `${runs} run${runs === 1 ? '' : 's'}`, ['needs 5']);
function row(base, key, label, effort, runs, cells, mark) {
	const [model, runtime] = key.split('|');
	return {
		...base, key, model, label, effort, effortText: effort || 'effort unknown', runtime: runtime === 'codex' ? 'Codex' : 'Claude Code',
		mark, runs, head: `${runtime} · `, headRuns: [{ text: String(runs), strong: true }, { text: ' runs' }],
		sheetHead: `${runtime} · ${runs} runs`, cells: Object.fromEntries(JOBS.map((j) => [j.id, cells[j.id] ?? null])),
	};
}
const K = (family, modelOrder, effortOrder, runs) => ({
	family, modelOrder, effortOrder, verdicts: [0, 0, 0], rank: null, runs, passed: null, decided: null, cost: null, costUnit: null, costJob: null, lastRunAt: null,
});
function prodBoard(extraJobs = 0, { twin = false } = {}) {
	const golden = fixture('scoreboard-by-model.json');
	const base = golden.views[0].models[0];
	const jobs = [...JOBS, ...Array.from({ length: extraJobs }, (_, i) => ({ id: `extra-${i}`, label: `Extra job ${i + 1}` }))];
	const fill = (cells) => Object.fromEntries(jobs.map((j) => [j.id, cells[j.id] ?? (j.id.startsWith('extra') ? NED(2) : null)]));
	const models = [
		row(base, 'anthropic/claude-opus-5-5|claude-code|low', 'Opus 5.5', 'low', 2, { tests: FEW(2) }, 'claude'),
		row(base, 'anthropic/claude-opus-5-5|claude-code|medium', 'Opus 5.5', 'medium', 9, { fix: FEW(1), tests: NED(3) }, 'claude'),
		row(base, 'anthropic/claude-opus-5-5|claude-code|high', 'Opus 5.5', 'high', 820, {
			build: cell('fine', 'Fine', ['412 runs', 'passed review 151 of 180, 120 on the first try']),
			fix: cell('avoid', 'Avoid', ['cheated in 2 of 5 runs']), tests: cell('fine', 'Fine', ['benchmark', '40 runs']), research: NED(4),
		}, 'claude'),
		row(base, 'anthropic/claude-sonnet-5-5|claude-code|high', 'Sonnet 5.5', 'high', 5, { fix: FEW(4) }, 'claude'),
		row(base, 'deepseek/deepseek-v4.1-flash|opencode|max', 'DeepSeek V4.1 Flash', 'max', 143, {
			tests: cell('recommended', 'Recommended', ['passed blind review 4 of 5']), research: cell('recommended', 'Recommended', ['5 of 10', 'benchmark']),
		}, null),
		row(base, 'deepseek/deepseek-v4.1-flash|opencode|high', 'DeepSeek V4.1 Flash', 'high', 69, { research: NED(4) }, null),
		row(base, 'openai/gpt-6.1-sol|codex|high', 'Sol 6.1', 'high', 33, { fix: cell('recommended', 'Recommended', ['10 of 14']) }, 'codex'),
		...(twin ? [{ ...row(base, 'anthropic/claude-opus-5-5|omp|high', 'Opus 5.5', 'high', 4, { fix: FEW(4) }, 'claude'), runtime: 'OMP' }] : []),
	].map((m) => ({ ...m, cells: fill(m.cells) }));
	const keys = {
		[models[0].key]: K('anthropic', 0, 2, 2), [models[1].key]: K('anthropic', 0, 3, 9), [models[2].key]: K('anthropic', 0, 4, 820),
		[models[3].key]: K('anthropic', 1, 4, 5), [models[4].key]: K('deepseek', 3, 6, 143), [models[5].key]: K('deepseek', 3, 4, 69),
		[models[6].key]: K('openai', 4, 4, 33),
		...(twin ? { [models[7].key]: K('anthropic', 0, 4, 4) } : {}),
	};
	const views = golden.views.map((v) => ({ ...v, jobs, models }));
	return {
		...fixture('scoreboard-view.json'),
		byModel: { ...golden, views },
		groups: {
			families: [
				{ id: 'anthropic', label: 'Anthropic · Claude', short: 'Claude', order: 1 },
				{ id: 'deepseek', label: 'DeepSeek', short: 'DeepSeek', order: 3 },
				{ id: 'openai', label: 'OpenAI · GPT, Codex', short: 'GPT', order: 2 },
			],
			efforts: ['none', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max', 'ultrathink'],
			views: { pipeline: keys, 'pm-users': keys },
		},
	};
}

async function openBoard(t, p, view) {
	await t.app.signIn();
	await t.page.route((u) => new URL(u).pathname === '/api/scoreboard', (r) => r.fulfill({ json: view }));
	await t.page.evaluate(() => { try { localStorage.removeItem('aac.scoreboard.sort.v1'); localStorage.removeItem('aac.scoreboard.group.v1'); } catch {} });
	await t.goto(`/app/scoreboard?safe=${p.safe}`, { settleMs: 300 });
	await t.page.waitForSelector('.picks');
	await t.page.evaluate(() => {
		const seg = [...document.querySelectorAll('.seg button')].find((b) => /Our pipeline/.test(b.textContent));
		seg?.click();
	});
	await t.page.waitForTimeout(250);
}

const listOrder = () => {
	const list = document.querySelector('.sb-models');
	if (!list || getComputedStyle(list).display === 'none') return null;
	const lr = list.getBoundingClientRect();
	const kids = [...list.children];
	const out = { listLeft: lr.left, listRight: lr.right, columns: getComputedStyle(list).gridTemplateColumns.split(' ').length, models: [] };
	kids.forEach((el, i) => {
		if (!el.classList.contains('sbm-mod')) return;
		const h = el.getBoundingClientRect();
		const rows = [];
		for (let j = i + 1; j < kids.length && kids[j].matches('.sbm.sub'); j++) {
			const r = kids[j].getBoundingClientRect();
			rows.push({ effort: kids[j].querySelector('.sbm-head .t')?.textContent.trim(), left: r.left, top: r.top, bottom: r.bottom });
		}
		const after = kids[i + 1 + rows.length];
		const next = after && after.classList.contains('sbm') ? after.getBoundingClientRect() : null;
		out.models.push({ name: el.textContent.trim(), left: h.left, right: h.right, top: h.top, bottom: h.bottom, rows, next: next && { top: next.top } });
	});
	return out;
};


async function openStatus(t, p, spendByStream = fixture('spend-by-stream.json')) {
	const design = { ...fixture('status-design-view.json'), spendByStream, generatedAt: new Date().toISOString() };
	await t.app.signIn();
	await t.page.route((u) => new URL(u).pathname === '/api/status', (r) => r.fulfill({ json: design }));
	await t.page.route((u) => new URL(u).pathname === '/api/status/answers', (r) => r.fulfill({ json: { results: [] } }));
	await t.page.route((u) => new URL(u).pathname.startsWith('/api/status/files/'), (r) => r.fulfill({ status: 404, body: '' }));
	await t.goto(`/app/status?e2e&safe=${p.safe}`, { settleMs: 300 });
	await t.page.waitForSelector('#cards');
}

const sheetFloor = () => {
	const host = document.querySelector('.sheet-host');
	const sheet = host?.querySelector('.sheet');
	if (!sheet) return null;
	const s = sheet.getBoundingClientRect();
	const st = getComputedStyle(document.documentElement);
	const safeBottom = parseFloat(st.getPropertyValue('--safe-bottom')) || 0;
	const name = (el) => (el ? `${el.tagName.toLowerCase()}${el.className && typeof el.className === 'string' ? `.${el.className.trim().split(/\s+/).join('.')}` : ''}` : 'nothing');
	const probes = [];
	for (const y of [innerHeight - 4, innerHeight - 40, innerHeight - 78]) {
		for (const x of [8, innerWidth / 2, innerWidth - 8]) {
			const el = document.elementFromPoint(x, y);
			probes.push({ x: Math.round(x), y: Math.round(y), inHost: !!el?.closest('.sheet-host'), el: name(el) });
		}
	}
	const rail = document.querySelector('.rail');
	const account = rail && getComputedStyle(rail).display !== 'none' ? rail.querySelector('button[aria-label="Account"]') : null;
	let accountCover = null;
	if (account) {
		const a = account.getBoundingClientRect();
		const el = document.elementFromPoint(a.left + a.width / 2, a.top + a.height / 2);
		accountCover = { inHost: !!el?.closest('.sheet-host'), el: name(el), y: Math.round(a.top) };
	}
	const body = document.body.getBoundingClientRect();
	const clippers = [];
	for (const start of [host, document.querySelector('.rail')]) {
		for (let el = start?.parentElement; el && el !== document.documentElement; el = el.parentElement) {
			const cs = getComputedStyle(el);
			if (cs.position === 'fixed' && (cs.overflowX !== 'visible' || cs.overflowY !== 'visible')) clippers.push(`${name(el)} (${cs.overflowX}/${cs.overflowY})`);
		}
	}
	return {
		clippers: [...new Set(clippers)],
		bodyTop: body.top, bodyBottom: body.bottom, bodyPos: getComputedStyle(document.body).position,
		sheetBottom: s.bottom, sheetTop: s.top, h: innerHeight, safeBottom,
		padBottom: parseFloat(getComputedStyle(sheet).paddingBottom) || 0, probes, accountCover,
	};
};

export const tests = {
	async 'phone poses: Scoreboard model headings sit above their own efforts (M3)'(t) {
		for (const p of [POSE.iphonePortrait, { ...POSE.iphoneLandscape, twoAcross: true }, { ...POSE.duoOpenUpright, twoAcross: true }]) {
			await t.step(p.name, async () => {
				await poseContext(t, p);
				await openBoard(t, p, prodBoard());
				const facts = await t.page.evaluate(listOrder);
				await t.check(`${p.name}: the list layout shows`, !!facts, 'the .sb-models list is hidden at this pose', { hard: true });
				await t.check(`${p.name}: the grouped list has model headings`, facts.models.length >= 2, JSON.stringify(facts));
				await t.equal(`${p.name}: no model mark is a broken image`, (await t.page.evaluate(brokenMarks, '.sb-models')).join(' | '), '');
				if (p.twoAcross) {
					const opus = facts.models.find((m) => m.name.startsWith('Opus 5.5'));
					const [low, medium] = opus?.rows ?? [];
					await t.equal(`${p.name}: the list has two columns`, facts.columns, 2);
					await t.check(`${p.name}: Opus 5.5 low and medium share a line, medium on the right`,
						!!low && !!medium && /^low/i.test(low.effort ?? '') && /^medium/i.test(medium.effort ?? '') && medium.left > low.left + 40
							&& Math.min(low.bottom, medium.bottom) - Math.max(low.top, medium.top) >= 0.8 * Math.min(low.bottom - low.top, medium.bottom - medium.top),
						JSON.stringify(opus));
				}
				for (const m of facts.models) {
					const where = JSON.stringify(m);
					await t.check(`${p.name}: ${m.name} heading spans the list from its left edge`, Math.abs(m.left - facts.listLeft) <= 1 && Math.abs(m.right - facts.listRight) <= 1, where);
					await t.check(`${p.name}: ${m.name} efforts all sit below its heading`, m.rows.length > 0 && m.rows.every((r) => r.top >= m.bottom - 1), where);
					await t.check(`${p.name}: ${m.name} first effort starts at the left`, Math.abs(m.rows[0].left - facts.listLeft) <= 9, where);
					await t.check(`${p.name}: ${m.name} efforts read in order`, m.rows.every((r, i) => i === 0 || r.top > m.rows[i - 1].top + 1 || r.left > m.rows[i - 1].left + 1), where);
					const last = m.rows.at(-1);
					await t.check(`${p.name}: the card after ${m.name} starts a new line`, !m.next || m.next.top >= last.bottom - 1, where);
				}
				await t.page.evaluate(() => document.querySelector('.sb-models .sbm-mod')?.scrollIntoView({ block: 'start' }));
				await t.page.waitForTimeout(150);
				await t.shot(`m3-${p.name}`, `M3 ${p.name}: By model and effort, each heading above its own efforts`);
			});
		}
	},

	async 'phone poses: the wide Scoreboard table fits its card (M4)'(t) {
		const p = POSE.duoOpenLandscape;
		await poseContext(t, p);
		await openBoard(t, p, prodBoard());
		await t.page.waitForSelector('.sb-matrix table');
		const fit = await t.page.evaluate(() => {
			const box = document.querySelector('.sb-matrix');
			const b = box.getBoundingClientRect();
			const cells = [...box.querySelectorAll('th, td')].filter((c) => c.getClientRects().length && getComputedStyle(c).display !== 'none');
			const spill = cells.filter((c) => c.scrollWidth > c.clientWidth + 1).map((c) => c.textContent.trim().slice(0, 40));
			const cut = [];
			const walker = document.createTreeWalker(box, NodeFilter.SHOW_TEXT);
			for (let n = walker.nextNode(); n; n = walker.nextNode()) {
				if (!n.textContent.trim() || !n.parentElement.getClientRects().length) continue;
				const range = document.createRange();
				range.selectNodeContents(n);
				for (const r of range.getClientRects()) if (r.width && (r.right > b.right + 0.5 || r.left < b.left - 0.5)) cut.push(n.textContent.trim().slice(0, 30));
			}
			return { scroll: box.scrollWidth, client: box.clientWidth, spill, cut };
		});
		await t.check('duo-open-landscape: the table is no wider than its card', fit.scroll <= fit.client + 1, `table ${fit.scroll} in a ${fit.client} card`);
		await t.check('duo-open-landscape: no cell spills past its column', fit.spill.length === 0, fit.spill.join(' | '));
		await t.check('duo-open-landscape: no word is cut at the card edge', fit.cut.length === 0, fit.cut.join(' | '));
		const broken = await t.page.evaluate(() => [...document.querySelectorAll('.sb-matrix .vsub .nw')].filter((n) => {
			if (!n.getClientRects().length || n.getBoundingClientRect().height < 24) return false;
			const td = n.closest('td');
			const cs = getComputedStyle(td);
			const room = td.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight);
			const probe = document.createElement('span');
			probe.style.cssText = 'position:absolute;visibility:hidden;white-space:nowrap';
			probe.textContent = n.textContent;
			n.parentElement.appendChild(probe);
			const one = probe.getBoundingClientRect().width;
			probe.remove();
			return one <= room;
		}).map((n) => n.textContent));
		await t.check('duo-open-landscape: verdict notes break only between their parts (or inside a part wider than its column)', broken.length === 0, broken.join(' | '));
		await t.equal('duo-open-landscape: no word in the table splits across lines', (await t.page.evaluate(splitWords)).join(' | '), '');
		await t.equal('duo-open-landscape: no model mark is a broken image', (await t.page.evaluate(brokenMarks, '.sb-matrix')).join(' | '), '');
		await t.page.evaluate(() => document.querySelector('.sb-matrix').scrollIntoView({ block: 'start' }));
		await t.page.waitForTimeout(150);
		await t.shot('m4-duo-open-landscape', 'M4 Duo open landscape: the five-job table fits its card');

		await t.step('two runtimes of Opus 5.5 at high are named apart, and Pass keeps a margin', async () => {
			await poseContext(t, p);
			await openBoard(t, p, prodBoard(0, { twin: true }));
			await t.page.waitForSelector('.sb-matrix table');
			const named = await t.page.evaluate(() => {
				const box = document.querySelector('.sb-matrix');
				const card = box.getBoundingClientRect();
				let model = '';
				const highs = [];
				for (const tr of box.querySelectorAll('tbody tr')) {
					if (tr.classList.contains('sb-mod')) model = tr.querySelector('.t')?.textContent.trim() ?? '';
					else if (tr.classList.contains('sb-fam')) model = '';
					else if (tr.matches('[data-row].sub') && model === 'Opus 5.5' && tr.querySelector('.eff-w')?.textContent.trim() === 'high') {
						highs.push([...tr.querySelectorAll('.mname .r')].filter((r) => r.getClientRects().length).map((r) => r.textContent.trim()).join(' '));
					}
				}
				const passHead = [...box.querySelectorAll('thead th.num-col:not(.last-col) .cap')][0];
				const passCells = [...box.querySelectorAll('tbody td.num-col:not(.last-col)')].filter((td) => td.textContent.trim());
				const textRight = (el) => { const range = document.createRange(); range.selectNodeContents(el); return range.getBoundingClientRect().right; };
				const margins = [passHead, ...passCells].map((el) => Math.round((card.right - textRight(el)) * 10) / 10);
				const firstLeft = (() => { const td = box.querySelector('tbody tr[data-row] td:first-child'); const range = document.createRange(); range.selectNodeContents(td.querySelector('.t')); return range.getBoundingClientRect().left - card.left; })();
				return { highs, margins, firstLeft: Math.round(firstLeft * 10) / 10 };
			});
			const facts = JSON.stringify(named);
			await t.check('both Opus 5.5 high rows show their runtime', named.highs.length === 2 && named.highs.every(Boolean), facts);
			await t.check('the two runtimes read differently', new Set(named.highs).size === 2 && named.highs.includes('Claude Code') && named.highs.includes('OMP'), facts);
			await t.check('the Pass header and values end at least 10 px inside the card, like the first column starts', named.margins.length > 1 && named.margins.every((m) => m >= 10), facts);
			await t.equal('twin rows: no word in the table splits across lines', (await t.page.evaluate(splitWords)).join(' | '), '');
			await t.page.evaluate(() => document.querySelector('.sb-matrix').scrollIntoView({ block: 'start' }));
			await t.page.waitForTimeout(150);
			await t.shot('m4-duo-open-landscape-twins', 'Duo open landscape: Opus 5.5 high rows say Claude Code and OMP under "high"; PASS ends inside the card with the same margin as the first column');
		});

		await poseContext(t, p);
		await openBoard(t, p, prodBoard(4));
		await t.page.waitForSelector('.sb-matrix table');
		const held = await t.page.evaluate(async () => {
			const box = document.querySelector('.sb-matrix');
			box.scrollIntoView({ block: 'start' });
			box.scrollLeft = box.scrollWidth;
			await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
			const b = box.getBoundingClientRect();
			const names = [...box.querySelectorAll('tbody tr[data-row] td:first-child')].filter((td) => {
				const r = td.getBoundingClientRect();
				return r.top >= 0 && r.top + 12 <= innerHeight;
			}).map((td) => {
				const r = td.getBoundingClientRect();
				const el = document.elementFromPoint(r.left + 8, r.top + Math.min(10, r.height / 2));
				return { left: r.left, top: el?.closest('td') === td };
			});
			const heads = [...box.querySelectorAll('.sb-fam-in, tr.sb-mod .mname')].filter((el) => {
				const r = el.getBoundingClientRect();
				return r.top >= 0 && r.bottom <= innerHeight;
			}).map((el) => ({ text: el.textContent.trim(), left: el.getBoundingClientRect().left }));
			return { scrolled: box.scrollLeft, wider: box.scrollWidth > box.clientWidth + 1, left: b.left, names, heads };
		});
		await t.check('nine jobs: the table scrolls sideways', held.wider && held.scrolled > 0, JSON.stringify(held).slice(0, 300));
		await t.check('nine jobs: every row name stays at the card edge after scrolling', held.names.length > 0 && held.names.every((n) => Math.abs(n.left - held.left) <= 1.5 && n.top), JSON.stringify(held).slice(0, 400));
		await t.check('nine jobs: the family and model headings stay in view after scrolling', held.heads.length > 0 && held.heads.every((h) => h.left >= held.left - 0.5 && h.left <= held.left + 24), JSON.stringify(held.heads));
		await t.equal('nine jobs: no word in the table splits across lines', (await t.page.evaluate(splitWords)).join(' | '), '');
		await t.page.evaluate(() => document.querySelector('.sb-matrix').scrollIntoView({ block: 'start' }));
		await t.shot('m4-duo-open-landscape-scrolled', 'M4 nine jobs, scrolled to the end: the Model and effort column stays');
	},

	async 'phone poses: an open Status thread sheet reaches the bottom (M5)'(t) {
		for (const p of [POSE.duoOpenLandscape, POSE.iphoneLandscape, POSE.duoOpenUpright, POSE.iphonePortrait, POSE.duoFolded, POSE.duoFoldedTurned]) {
			await t.step(p.name, async () => {
				await poseContext(t, p);
				await openStatus(t, p);
				if (await t.page.locator('.c2-pane .c2-sheet').isVisible()) {
					await t.check(`${p.name}: the wide pane shows the thread (no sheet at this width)`, true);
					return;
				}
				await t.page.locator('.c2-row').last().scrollIntoViewIfNeeded();
				await t.page.evaluate(() => window.scrollTo(0, document.documentElement.scrollHeight));
				await t.page.waitForTimeout(200);
				const before = await t.page.evaluate(() => ({ y: scrollY, doc: document.documentElement.scrollHeight, body: document.body.getBoundingClientRect().height, h: innerHeight }));
				await t.page.locator('.c2-row').last().click();
				await t.page.waitForSelector('.sheet-host .sheet', { timeout: 5000 });
				await t.page.waitForTimeout(500);
				const f = await t.page.evaluate(sheetFloor);
				await t.check(`${p.name}: the sheet is open`, !!f, 'no sheet', { hard: true });
				t.log?.(`${p.name} scroll lock: before ${JSON.stringify(before)} after body ${Math.round(f.bodyTop)}..${Math.round(f.bodyBottom)} ${f.bodyPos}`);
				await t.check(`${p.name}: the locked page still covers the screen (its box reaches the bottom)`, f.bodyBottom >= f.h - 0.5, `before ${JSON.stringify(before)}; locked body ${Math.round(f.bodyTop)}..${Math.round(f.bodyBottom)} (${f.bodyPos}) of ${f.h}`);
				await t.check(`${p.name}: no fixed ancestor clips the sheet or the rail`, f.clippers.length === 0, f.clippers.join(' | '));
				await t.check(`${p.name}: the sheet reaches the screen's bottom`, Math.abs(f.sheetBottom - f.h) <= 1, `sheet ${Math.round(f.sheetTop)}-${Math.round(f.sheetBottom)} of ${f.h}`);
				const bad = f.probes.filter((x) => !x.inHost);
				await t.check(`${p.name}: only the sheet or its scrim paints the bottom 80 px`, bad.length === 0, bad.map((x) => `${x.x},${x.y}: ${x.el}`).join(' | '));
				if (f.accountCover) await t.check(`${p.name}: the rail's Account button is under the scrim, not a band`, f.accountCover.inHost, JSON.stringify(f.accountCover));
				await t.check(`${p.name}: the sheet's last row clears the home indicator`, f.padBottom >= f.safeBottom, `padding ${f.padBottom} for a ${f.safeBottom} inset`);
				await t.shot(`m5-${p.name}`, `M5 ${p.name}: the Status thread sheet down to the screen's bottom`);
			});
		}
	},

	async 'phone poses: an empty meter cell says Not reported, or Unavailable after a failed read'(t) {
		for (const p of [POSE.iphonePortrait, POSE.duoOpenLandscape]) {
			await t.step(p.name, async () => {
				await poseContext(t, p);
				await t.app.stub('/api/accounts/dashboard', homeAccounts());
				await t.app.stub('/api/claude/desktop-profiles', homeProfiles());
				await t.app.open({ page: 'home', query: `safe=${p.safe}` });
				await t.until('Home drew its rows', () => document.querySelectorAll('.route:not([hidden]) .hrow').length >= 5, null, { timeout: 45000, hard: true });
				const cells = await t.page.evaluate(() => [...document.querySelectorAll('.route:not([hidden]) .hrow')].flatMap((r) =>
					[...r.querySelectorAll('.hcell.empty')].map((c) => ({ row: r.getAttribute('data-row'), text: c.textContent.replace(/\s+/g, ' ').trim(), track: !!c.querySelector('.um-track') }))));
				const codex = cells.filter((c) => c.row === 'codex:third');
				await t.check(`${p.name}: the Codex account with no 5-hour window has an empty cell`, codex.length === 1, JSON.stringify(cells));
				await t.check(`${p.name}: the healthy Codex row's absent 5-hour cell says Not reported`, codex.length === 1 && /Not reported$/.test(codex[0].text), JSON.stringify(codex));
				const failed = cells.filter((c) => c.row === 'claude:max-e');
				await t.check(`${p.name}: the failed-refresh Claude row's missing Weekly cell says Unavailable`, failed.some((c) => /Weekly\s*Unavailable$/.test(c.text)), JSON.stringify(failed));
				await t.check(`${p.name}: no cell of the failed-refresh row says Not reported`, failed.every((c) => !/Not reported/.test(c.text)), JSON.stringify(failed));
				const all = await t.page.evaluate(() => [...document.querySelectorAll('.route:not([hidden]) .hrow[data-row="claude:max-e"] .hcell')].map((c) => ({
					cap: c.querySelector('.hcell-cap')?.textContent.trim() || '', empty: c.classList.contains('empty'),
					num: c.querySelector('.um-num')?.textContent.trim() || '', na: (c.querySelector('.um-na, .hcell-nr')?.textContent || '').trim(),
					text: c.textContent.replace(/\s+/g, ' ').trim(),
				})));
				const by = (cap) => all.find((c) => c.cap === cap);
				await t.check(`${p.name}: the failed row has its 5-hour, Weekly and Fable cells`, all.length === 3 && ['5-hour', 'Weekly', 'Fable'].every((cap) => by(cap)), JSON.stringify(all));
				await t.check(`${p.name}: the failed row's kept 5-hour reading shows its number`, by('5-hour')?.num === '62%' && !by('5-hour')?.na, JSON.stringify(by('5-hour')));
				await t.check(`${p.name}: the failed row's missing Weekly says Unavailable`, by('Weekly')?.empty === true && by('Weekly')?.na === 'Unavailable', JSON.stringify(by('Weekly')));
				await t.check(`${p.name}: the failed Max row's keyed Fable meter says Unavailable`, by('Fable')?.empty === false && by('Fable')?.na === 'Unavailable' && !by('Fable')?.num, JSON.stringify(by('Fable')));
				await t.check(`${p.name}: no cell of the failed-refresh row, keyed or empty, says Not reported`, all.length > 0 && all.every((c) => !/Not reported/.test(c.text)), JSON.stringify(all));
				const healthy = cells.filter((c) => c.row !== 'claude:max-e');
				await t.check(`${p.name}: every other empty cell (all on good reads) says Not reported`, healthy.length > 0 && healthy.every((c) => /Not reported$/.test(c.text)), JSON.stringify(healthy));
				await t.check(`${p.name}: no empty cell draws a track`, cells.every((c) => !c.track), JSON.stringify(cells));
				await t.page.click('.hlegend button');
				await t.text('.hpop', /Not reported\s*the provider sends no reading for this window on this account/);
				await t.shot(`not-reported-${p.name}`, `${p.name}: Home with Not reported and Unavailable cells and the legend open`);
			});
		}
	},

	async 'phone poses: a failed Antigravity read leaves each quota cell Unavailable and a no-quota plan shows no sentence and no meter'(t) {
		const cases = JSON.parse(fs.readFileSync(new URL('../../../../tests/spec/views/home/cases.json', import.meta.url), 'utf8'));
		const { dashboard } = cases.cases.find(({ name }) => name === 'antigravity-plan#9');
		const [enterprise, pro] = dashboard.accounts;
		const noQuotaText = 'No Antigravity quota on this plan';
		const now = new Date().toISOString();
		const resetAt = new Date(Date.now() + 60 * 60_000).toISOString();
		const live = { ...enterprise, plan: 'Gemini Enterprise Business', fetchedAt: now, sampledAt: now };
		const failed = [['error', 'Refresh failed'], ['needs_sign_in', 'Sign-in needed']].map(([status, label]) => ({
			label,
			account: {
				...live, id: `${live.id}-${status}`, email: `${status}@example.test`, status, sampledAt: null,
				capabilities: { ...live.capabilities, antigravityProfileId: `workspace-${status}` },
			},
		}));
		const noQuota = {
			...live, id: `${live.id}-no_quota`, email: 'no_quota@example.test', status: 'no_quota', message: null, sampledAt: null,
			capabilities: { ...live.capabilities, antigravityProfileId: 'workspace-no_quota' },
		};
		const quota = { ...pro, fetchedAt: now, sampledAt: now, windows: pro.windows.map((window) => ({ ...window, resetAt })) };
		for (const p of [POSE.iphonePortrait, POSE.duoOpenLandscape]) {
			await t.step(p.name, async () => {
				await poseContext(t, p);
				await t.app.stub('/api/accounts/dashboard', { ...dashboard, updatedAt: now, accounts: [live, quota, noQuota, ...failed.map(({ account }) => account)] });
				await t.app.stub('/api/claude/desktop-profiles', { profiles: [] });
				await t.app.stub('/api/antigravity/profiles', { schemaVersion: 1, hostId: 'ubuntu', profiles: [] });
				await t.app.open({ page: 'home', query: `safe=${p.safe}` });
				const rowSelector = (id) => `.route:not([hidden]) .hrow[data-row="${id}"]`;
				await t.page.locator(rowSelector(live.id)).waitFor({ state: 'visible', timeout: 45000 });
				const readRow = (id) => t.page.locator(rowSelector(id)).evaluate((row) => ({
					text: row.textContent,
					meta: row.querySelector('.hmeta').textContent,
					explanation: row.querySelector('.hamts')?.textContent.trim() ?? '',
					cells: [...row.querySelectorAll('.hcell')].map((cell) => ({
						words: cell.querySelector('.hcell-nr, .um-na')?.textContent.trim() ?? '',
						hasReading: !!cell.querySelector('.um-track, .um-num'),
						hasNumber: !!cell.querySelector('.um-num'),
					})),
				}));
				const liveRow = await readRow(live.id);
				await t.check(`${p.name}: the live Enterprise read without windows shows no percent in its four cells`, liveRow.cells.length === 4 && liveRow.cells.every((cell) => !cell.hasNumber), JSON.stringify(liveRow));
				const noQuotaRow = await readRow(noQuota.id);
				await t.equal(`${p.name}: the no-quota plan has no explanation line`, noQuotaRow.explanation, '');
				await t.check(`${p.name}: the no-quota plan never shows the no-quota sentence`, !noQuotaRow.text.includes(noQuotaText), JSON.stringify(noQuotaRow));
				await t.check(`${p.name}: the no-quota plan has four blank cells and no meter`, noQuotaRow.cells.length === 4 && noQuotaRow.cells.every((cell) => !cell.words && !cell.hasReading), JSON.stringify(noQuotaRow));
				for (const { label, account } of failed) {
					const row = await readRow(account.id);
					await t.check(`${p.name}: ${label} has four Unavailable cells without quota values`, row.meta.includes(label) && row.cells.length === 4 && row.cells.every((cell) => cell.words === 'Unavailable' && !cell.hasReading), JSON.stringify(row));
					await t.equal(`${p.name}: ${label} does not explain the plan`, row.explanation, '');
				}
			});
		}
	},

	async 'phone poses: Duo Safari keeps three Home meters aligned'(t) {
		const p = POSE.duoFoldedSafari;
		await poseContext(t, p);
		await t.app.stub('/api/accounts/dashboard', homeAccounts());
		await t.app.stub('/api/claude/desktop-profiles', homeProfiles());
		await t.app.open({ page: 'home', query: `safe=${p.safe}` });
		const section = t.page.locator('.hsec[data-sec="claude"] .htable.cols-3');
		await section.waitFor({ state: 'visible' });
		const layout = await section.evaluate((table) => {
			const boxes = (parent, selector) => [...parent.querySelectorAll(selector)].map((element) => {
				const { left, top, right } = element.getBoundingClientRect();
				return { left, top, right, clipped: element.scrollWidth > element.clientWidth + 1 };
			});
			return {
				width: table.getBoundingClientRect().width,
				headers: boxes(table, '.hhead .hcol'),
				rows: [...table.querySelectorAll('.hrow')].map(row => boxes(row, '.hcells > .hcell')),
			};
		});
		const facts = JSON.stringify(layout);
		const sameLine = cells => cells.length === 3 && cells.every(cell => Math.abs(cell.top - cells[0].top) < 1);
		await t.check('the Home card is about 272 px wide (the 382 px Safari window less the 84 px rail)', layout.width >= 262 && layout.width <= 285, facts);
		await t.check('all three column labels sit on one line', sameLine(layout.headers), facts);
		await t.check('all account meters line up under those labels', layout.rows.length > 0 && layout.rows.every(cells =>
			sameLine(cells) && cells.every((cell, i) => Math.abs(cell.left - layout.headers[i].left) < 1
				&& Math.abs(cell.right - layout.headers[i].right) < 1)), facts);
		await t.check('the compact cells contain their text', [...layout.headers, ...layout.rows.flat()].every(cell => !cell.clipped), facts);
	},

	async 'phone poses: Home review failed Codex tooltip shows no reset'(t) {
		const p = POSE.iphonePortrait;
		await poseContext(t, p);
		const dashboard = homeAccounts();
		const codex = dashboard.accounts.filter(account => account.provider === 'codex');
		const failed = codex[0];
		const five = failed.windows.find(window => window.key === 'five_hour');
		for (const account of codex) account.windows = account.windows.filter(window => window.key !== 'five_hour');
		failed.status = 'error';
		failed.windows.unshift({ ...five, status: 'error', usedPercent: null, remainingPercent: null });
		await t.app.stub('/api/accounts/dashboard', dashboard);
		await t.app.stub('/api/claude/desktop-profiles', homeProfiles());
		await t.app.open({ page: 'home', query: `safe=${p.safe}` });
		const section = t.page.locator('.hsec[data-sec="codex"]');
		const meter = section.locator('.hrow[data-row="codex:primary"] .hcell').first().locator('.um');
		await t.text('.hsec[data-sec="codex"] .hcol:nth-child(2)', /5-hour/i);
		await t.equal('the keyed meter says Unavailable', (await meter.innerText()).trim(), 'Unavailable');
		await meter.tap();
		const tip = meter.locator('.um-card');
		await tip.waitFor({ state: 'visible' });
		const reset = await tip.locator('dt').filter({ hasText: /^Reset$/ }).locator('xpath=following-sibling::dd[1]').innerText();
		await t.equal('the failed meter tooltip says No reset reported', reset.trim(), 'No reset reported');
	},

	async 'phone poses: Home review folded Duo keeps meter words together'(t) {
		for (const w of [400, 384]) {
			const p = { ...POSE.duoFoldedSafari, w };
			await t.step(`folded Duo at ${w} px`, async () => {
				await poseContext(t, p);
				const dashboard = homeAccounts();
				dashboard.accounts[0].windows[0].resetAt = null;
				await t.app.stub('/api/accounts/dashboard', dashboard);
				await t.app.stub('/api/claude/desktop-profiles', homeProfiles());
				await t.app.open({ page: 'home', query: `safe=${p.safe}` });
				const section = t.page.locator('.hsec[data-sec="claude"]');
				await section.waitFor({ state: 'visible' });
				const copy = await section.locator('.um-na, .um-sub > span:first-child').evaluateAll(labels => labels.map(label => {
					const walker = document.createTreeWalker(label, NodeFilter.SHOW_TEXT);
					const lines = new Map();
					for (let node = walker.nextNode(); node; node = walker.nextNode()) {
						for (const word of node.textContent.matchAll(/\S+/g)) {
							const range = document.createRange();
							range.setStart(node, word.index);
							range.setEnd(node, word.index + word[0].length);
							const rect = range.getClientRects()[0];
							if (!rect) continue;
							const y = Math.round(rect.top);
							lines.set(y, [...(lines.get(y) || []), word[0]]);
						}
					}
					return [...lines.entries()].sort(([a], [b]) => a - b).map(([, words]) => words);
				}).filter(lines => lines.length > 0));
				const orphans = copy.filter(lines => lines.length > 1 && lines.at(-1).length === 1);
				await t.check('the final line has no isolated word or duration unit', copy.length >= 8 && orphans.length === 0, JSON.stringify(orphans));
				const max = section.locator('.hrow[data-row="claude:max-c"]');
				const fable = max.locator('.hcell').last().locator('.um');
				await fable.tap();
				await t.check('the tooltip keeps the full missing-reading wording', (await fable.locator('.um-card').innerText()).includes('Not reported yet'));
				const weekly = max.locator('.hcell').nth(1).locator('.um');
				await weekly.tap();
				await t.check('the tooltip keeps the full reset wording', /resets in \d+d \d+h/.test(await weekly.locator('.um-card').innerText()));
			});
		}
	},

	async 'phone poses: Duo landscape keeps Status spend columns reachable'(t) {
		const p = POSE.duoOpenLandscape;
		for (const wide of [false, true]) {
			await t.step(wide ? 'extra account columns' : 'six account columns and credits', async () => {
				const spend = fixture('spend-by-stream.json');
				const period = spend.periods[0];
				period.rows[0].label = 'Dashboard and desktop tray release verification';
				spend.defaultPeriod = period.id;
				const reading = period.rows[0].cells.find(Boolean);
				for (let i = 0; i < (wide ? 8 : 1); i++) {
					period.columns.push({ ...period.columns[0], id: `account-${i + 1}`, accountLabel: `Account ${i + 1}` });
					for (const row of period.rows) row.cells.push(row.bucket ? null : reading);
				}
				await poseContext(t, p);
				await openStatus(t, p, spend);
				const table = t.page.locator('.spend-table');
				await table.waitFor({ state: 'visible' });
				const layout = await table.evaluate((scroller) => {
					const scrollerRect = scroller.getBoundingClientRect();
					const headers = [...scroller.querySelectorAll('thead th')];
					const first = headers[0];
					const last = headers.at(-1);
					const atStart = first.getBoundingClientRect().left;
					const overflow = scroller.scrollWidth - scroller.clientWidth;
					scroller.scrollLeft = scroller.scrollWidth;
					return {
						overflow, columns: headers.length, scrolled: scroller.scrollLeft,
						streamShift: first.getBoundingClientRect().left - atStart,
						lastEdge: last.getBoundingClientRect().right - scrollerRect.right,
						pageOverflow: document.documentElement.scrollWidth - innerWidth,
					};
				});
				const facts = JSON.stringify(layout);
				await t.check('all fixture columns render', layout.columns === (wide ? 15 : 8), facts);
				await t.check('the status page fits its viewport', layout.pageOverflow <= 1, facts);
				await t.check('the last column is fully reachable', layout.lastEdge <= 1, facts);
				if (wide) {
					await t.check('the table scrolls and keeps Stream visible', layout.overflow > 0 && layout.scrolled > 0 && Math.abs(layout.streamShift) <= 1, facts);
				} else {
					await t.check('the normal table fits the card without sideways scroll', layout.overflow <= 1, facts);
				}
			});
		}
	},

	async 'phone poses: Duo landscape spend table keeps names whole and its footnote in view (N5)'(t) {
		const p = POSE.duoOpenLandscape;
		const spend = fixture('spend-by-stream.json');
		const period = spend.periods[0];
		spend.defaultPeriod = period.id;
		const reading = period.rows[0].cells.find(Boolean);
		for (let i = 0; i < 8; i++) {
			period.columns.push({ ...period.columns[0], id: `account-${i + 1}`, accountLabel: `Account ${i + 1}` });
			for (const row of period.rows) row.cells.push(row.bucket ? null : reading);
		}
		period.columns.push({ ...period.columns[0], id: 'claude:me|seven_day_fable', label: 'Claude seven day fable', accountLabel: 'me' });
		for (const row of period.rows) row.cells.push(row.bucket ? { ...reading, text: '25%' } : null);
		for (const row of period.rows) for (const credit of row.credits ?? []) if (credit.accountLabel === 'party') credit.accountLabel = 'sharedteam';
		period.credits = { label: 'Credits', accountLabel: 'all' };
		await poseContext(t, p);
		await openStatus(t, p, spend);
		const table = t.page.locator('.spend-table');
		await table.waitFor({ state: 'visible' });
		await table.scrollIntoViewIfNeeded();
		const seen = await table.evaluate(async (scroller) => {
			scroller.scrollLeft = scroller.scrollWidth;
			await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
			const box = scroller.getBoundingClientRect();
			const note = scroller.querySelector('tr.fold');
			const textRects = (el) => {
				const rects = [];
				const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
				for (let n = walker.nextNode(); n; n = walker.nextNode()) {
					if (!n.textContent.trim()) continue;
					const range = document.createRange();
					range.selectNodeContents(n);
					rects.push(...[...range.getClientRects()].filter((r) => r.width > 0));
				}
				return rects;
			};
			const noteRects = note ? textRects(note) : [];
			const split = [];
			for (const el of scroller.querySelectorAll('.credits small, thead .acct')) {
				const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
				for (let n = walker.nextNode(); n; n = walker.nextNode()) {
					for (const m of n.textContent.matchAll(/\S+/g)) {
						const word = document.createRange();
						word.setStart(n, m.index);
						word.setEnd(n, m.index + m[0].length);
						const tops = new Set([...word.getClientRects()].filter((r) => r.width > 0).map((r) => Math.round(r.top)));
						if (tops.size > 1) split.push(m[0]);
					}
				}
			}
			const orphans = [...scroller.querySelectorAll('.credits .ci')].filter((ci) => {
				const middles = textRects(ci).map((r) => (r.top + r.bottom) / 2);
				return middles.length > 0 && Math.max(...middles) - Math.min(...middles) > 6;
			}).map((ci) => ci.textContent);
			return {
				scrolled: scroller.scrollLeft, left: box.left, right: box.right, note: note?.textContent.replace(/\s+/g, ' ').trim() ?? '',
				noteLeft: noteRects.length ? Math.min(...noteRects.map((r) => r.left)) : null,
				noteRight: noteRects.length ? Math.max(...noteRects.map((r) => r.right)) : null,
				labels: [...scroller.querySelectorAll('.credits small')].map((el) => el.textContent), split, orphans,
			};
		});
		const facts = JSON.stringify(seen);
		await t.check('the table scrolled sideways', seen.scrolled > 0, facts, { hard: true });
		await t.check('the folded limit has its footnote', /Also: Claude seven day fable · me 25%/.test(seen.note), facts);
		await t.check('scrolled to the end, the footnote starts inside the card, not cut at the left', seen.noteLeft !== null && seen.noteLeft >= seen.left - 0.5 && seen.noteRight <= seen.right + 0.5, facts);
		await t.check('sharedteam is among the credit labels', seen.labels.includes('sharedteam'), facts, { hard: true });
		await t.check('no credit or account label breaks mid-word', seen.split.length === 0, facts);
		await t.check('each credit amount stays on the line with its account', seen.orphans.length === 0, facts);
		await t.crop('status-spend-scrolled-n5', '.spend-table', 'Duo open landscape, spend table scrolled to the end: sharedteam whole on one line with its amount; "Also: Claude seven day fable · me 25%" starts at the card left');
	},

	async 'phone poses: the Streams table scrolled to its end shows no column half under Stream (P2)'(t) {
		const streamsAtTheEnd = async (scroller) => {
			scroller.scrollLeft = scroller.scrollWidth;
			await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
			const opaque = (el) => {
				const m = getComputedStyle(el).backgroundColor.match(/[\d.]+/g)?.map(Number) ?? [];
				return m.length === 3 || (m.length === 4 && m[3] === 1);
			};
			const rows = [...scroller.querySelectorAll('thead tr, tbody tr:not(.fold)')];
			const head = scroller.querySelector('thead th');
			const edge = head.getBoundingClientRect().right;
			const peeks = [];
			const misaligned = [];
			const uncovered = [];
			const seeThrough = [];
			for (const row of rows) {
				const [held, ...rest] = row.children;
				const h = held.getBoundingClientRect();
				const name = held.textContent.replace(/\s+/g, ' ').trim();
				if (getComputedStyle(held).position !== 'sticky') misaligned.push(`${name}: not sticky`);
				if (Math.abs(h.right - edge) > 0.5) misaligned.push(`${name}: ends at ${h.right.toFixed(1)}, header at ${edge.toFixed(1)}`);
				if (!opaque(held)) seeThrough.push(name);
				for (const cell of rest) {
					const c = cell.getBoundingClientRect();
					if (c.left < edge - 1 && c.right > edge + 1) peeks.push(`${name}: ${cell.textContent.replace(/\s+/g, ' ').trim()} spans ${c.left.toFixed(1)}..${c.right.toFixed(1)} across ${edge.toFixed(1)}`);
				}
				for (const x of [h.left + 2, (h.left + h.right) / 2, h.right - 2]) {
					const hit = document.elementFromPoint(x, (h.top + h.bottom) / 2);
					if (hit && !held.contains(hit)) uncovered.push(`${name} at ${Math.round(x)}: ${hit.tagName.toLowerCase()}`);
				}
			}
			return { scrolled: scroller.scrollLeft, overflow: scroller.scrollWidth - scroller.clientWidth, edge, rows: rows.length, peeks, misaligned, uncovered, seeThrough };
		};
		for (const p of [POSE.duoOpenLandscape, POSE.duoFoldedSafari]) {
			for (const extra of [0, 1, 2, 3, 4, 5, 6]) {
				await t.step(`${p.name} with ${extra} more columns`, async () => {
					const spend = fixture('spend-by-stream.json');
					const period = spend.periods[0];
					spend.defaultPeriod = period.id;
					const labels = ['personal01', 'gmail', 'party', 'personal02', 'sharedteam', 'Account 6', 'Account 7'];
					period.columns.unshift({ ...period.columns[0], id: 'claude:party|seven_day_fable', label: 'Claude Day Fable', accountLabel: 'party' });
					for (const row of period.rows) row.cells.unshift(row.stream === 'P' ? { share: 0.06, text: '6%' } : null);
					for (let i = 0; i < extra; i++) {
						period.columns.push({ ...period.columns[1], id: `codex:${i}|seven_day`, label: 'Codex weekly', accountLabel: labels[i] });
						for (const row of period.rows) row.cells.push({ share: 0.2 + i / 100, text: `${20 + i}%` });
					}
					await poseContext(t, p);
					await openStatus(t, p, spend);
					const table = t.page.locator('.spend-table');
					const blocks = t.page.locator('.spend-blocks');
					await t.until('the Streams card drew', () => !!document.querySelector('.spend-table, .spend-blocks .sblock'), null, { timeout: 15000, hard: true });
					if (await t.page.locator('.sec-spend.collapsed').count()) {
						await t.page.locator('.sec-spend .plate-head-tap').tap();
						await t.until('the Streams card opened', () => !document.querySelector('.sec-spend.collapsed'), null, { timeout: 5000, hard: true });
					}
					if (!(await table.isVisible())) {
						await blocks.scrollIntoViewIfNeeded();
						await t.check(`${p.name}: no table, so no Stream column to slide under; the stream blocks show instead`, await blocks.isVisible(), '', { hard: true });
						if (extra === 0) await t.crop(`p2-${p.name}-blocks`, '.spend-blocks', `P2 ${p.name}: the narrow card shows stream blocks, no sideways table`);
						return;
					}
					await table.scrollIntoViewIfNeeded();
					const seen = await table.evaluate(streamsAtTheEnd);
					const facts = JSON.stringify(seen);
					await t.check(`${p.name} +${extra}: every row's Stream cell is sticky and ends at the header's edge`, seen.misaligned.length === 0, facts);
					await t.check(`${p.name} +${extra}: the Stream cells are opaque`, seen.seeThrough.length === 0, facts);
					await t.check(`${p.name} +${extra}: nothing paints over a Stream cell`, seen.uncovered.length === 0, facts);
					await t.check(`${p.name} +${extra}: at the scroll end no column sits half under Stream (no headless "P 6%")`, seen.peeks.length === 0, facts);
					if (extra === 6) await t.crop(`p2-${p.name}-scrolled-end`, '.spend-table', `P2 ${p.name}: Streams scrolled to the end; the first visible column starts at the Stream column's edge`);
				});
			}
		}
	},

	async 'phone poses: Duo folded Safari keeps the rail clear of the address bar (N6)'(t) {
		const safariBarBand = 96;
		for (const p of [POSE.duoFoldedSafari, POSE.duoFolded]) {
			await t.step(p.name, async () => {
				await poseContext(t, p);
				await t.app.stub('/api/accounts/dashboard', homeAccounts());
				await t.app.stub('/api/claude/desktop-profiles', homeProfiles());
				await t.app.open({ page: 'home', query: `safe=${p.safe}` });
				await t.until('the rail is drawn', () => !!document.querySelector('.rail button[aria-label="Account"]')?.getClientRects().length, null, { timeout: 45000, hard: true });
				const f = await t.page.evaluate(() => {
					const html = document.documentElement;
					const rail = document.querySelector('.rail');
					const box = (el) => { const r = el.getBoundingClientRect(); return { y: Math.round(r.top), b: Math.round(r.bottom) }; };
					const tabs = [...rail.querySelectorAll('a')].filter((a) => a.getClientRects().length);
					return {
						chrome: html.dataset.chrome, h: innerHeight, w: innerWidth,
						reserve: parseFloat(getComputedStyle(html).getPropertyValue('--rail-reserve')) || 0,
						firstTab: box(tabs[0]), lastTab: box(tabs.at(-1)), account: box(rail.querySelector('button[aria-label="Account"]')),
						fits: rail.scrollHeight <= rail.clientHeight + 1,
					};
				});
				const facts = JSON.stringify(f);
				await t.until('the account rows are drawn', () => document.querySelectorAll('.home .hrow').length >= 8, null, { timeout: 45000, hard: true });
				const names = await t.page.evaluate(() => [...document.querySelectorAll('.home .hrow')].map((row) => {
					const range = document.createRange();
					range.selectNodeContents(row.querySelector('.hemail'));
					const ink = range.getBoundingClientRect();
					const slot = row.querySelector('.hslot button')?.getBoundingClientRect();
					return { name: range.toString(), right: Math.round(ink.right), room: Math.round(slot?.left ?? row.getBoundingClientRect().right), lines: Math.round(ink.height / 18) };
				}));
				await t.check(`${p.name}: every account name ends before the buttons beside it`, names.length >= 8 && names.every((n) => n.right <= n.room), JSON.stringify(names));
				await t.check(`${p.name}: a name that fits its line stays on one line per part`, names.filter((n) => /^(codex\.second|fifth\.claude)@/.test(n.name)).every((n) => n.lines <= 2), JSON.stringify(names));
				await t.check(`${p.name}: a rail layout`, f.chrome === 'rail', facts, { hard: true });
				await t.check(`${p.name}: every rail control fits without scrolling`, f.fits, facts);
				if (p === POSE.duoFolded) {
					await t.check(`${p.name}: the installed app keeps the status-area reserve`, f.reserve === 252 && f.firstTab.y >= 252, facts);
				} else {
					await t.check(`${p.name}: Safari keeps the status area in its own strip, so the tabs start near the top`, f.reserve === 12 && f.firstTab.y <= 24, facts);
					await t.check(`${p.name}: Account ends above the band Safari's floating address bar covers`, f.account.b <= f.h - safariBarBand, facts);
					await t.check(`${p.name}: the tools follow the tabs`, f.account.y - f.lastTab.b <= 200, facts);
				}
				await t.crop(`rail-n6-${p.name}`, '.rail', `${p.name}: the rail; in Safari the tabs start at the top and Account ends well above the bottom ${safariBarBand} px`);
			});
		}
		await t.step('duo-open-safari-then-folded', async () => {
			await t.newContext({
				viewport: { width: 669, height: 869 }, screen: DUO_OPEN_SCREEN,
				isMobile: true, hasTouch: true, deviceScaleFactor: 1, serviceWorkers: 'block',
			});
			await t.app.stub('/api/accounts/dashboard', homeAccounts());
			await t.app.stub('/api/claude/desktop-profiles', homeProfiles());
			await t.app.open({ page: 'home', query: 'safe=0,0,0,0' });
			await t.until('the open Duo draws its frame', () => !!document.documentElement.dataset.chrome, null, { timeout: 45000, hard: true });
			const cdp = await t.page.context().newCDPSession(t.page);
			await cdp.send('Emulation.setDeviceMetricsOverride', {
				width: POSE.duoFoldedSafari.w, height: POSE.duoFoldedSafari.h, deviceScaleFactor: 1, mobile: true,
				screenWidth: DUO_SCREEN.width, screenHeight: DUO_SCREEN.height,
			});
			await t.until('folded, Safari keeps the status area in its own strip, so the rail drops the 252 px reserve', () => {
				const html = document.documentElement;
				const reserve = parseFloat(getComputedStyle(html).getPropertyValue('--rail-reserve')) || 0;
				const tab = [...document.querySelectorAll('.rail a')].find((a) => a.getClientRects().length);
				return html.dataset.chrome === 'rail' && reserve === 12 && screen.width === 466 && !!tab && tab.getBoundingClientRect().top <= 24;
			}, null, { timeout: 10000 });
		});
	},

	async 'phone poses: an Accounts card opens Details'(t) {
		if (t.args.homeDetails !== '1') return notRun(t, 'homeDetails=1');
		await poseContext(t, POSE.iphonePortrait);
		await t.app.open({ page: 'accounts', query: `safe=${POSE.iphonePortrait.safe}` });
		await t.until('Accounts drew a card', () => !!document.querySelector('.route:not([hidden]) .acc-item[data-row] .acc-row'), null, { timeout: 45000, hard: true });
		const row = t.page.locator('.route:not([hidden]) .acc-item[data-row] .acc-row').first();
		const [reply] = await Promise.all([
			t.page.waitForResponse((r) => new URL(r.url()).pathname === '/api/views/details', { timeout: 15000 }),
			row.tap(),
		]);
		await t.check('the native Details route answers the card', reply.status() === 200 && reply.headers()['x-aac-view'] === 'details@1', `HTTP ${reply.status()}`, { hard: true });
		await t.page.waitForSelector('[data-probe="details"]', { timeout: 10000 });
		await t.check('no "route not available" notice', await t.page.evaluate(() => !/not available on the Rust dashboard/.test(document.body.innerText)));
		await t.shot('accounts-card-details', 'Accounts: a card tap opens Details');
	},

	async 'phone poses: no rail control lies in the corner iOS keeps for the camera of the folded Duo'(t) {
		const reserved = [
			{ p: POSE.duoFoldedTurned, corner: { x: 594, y: 384, r: 678, b: 466 }, otherEnd: (f) => f.first.y === 12 },
			{ p: POSE.duoFoldedTurnedLeft, corner: { x: 0, y: 0, r: 84, b: 82 }, otherEnd: (f) => f.last.b === f.h - 34 },
		];
		const pages = ['home', 'analytics', 'accounts', 'status', 'scoreboard'];
		for (const { p, corner, otherEnd } of reserved) for (const page of pages) {
			await t.step(`${p.name} ${page}`, async () => {
				const tag = `${p.name} ${page}`;
				await poseContext(t, p);
				await t.app.stub('/api/accounts/dashboard', homeAccounts());
				await t.app.stub('/api/claude/desktop-profiles', homeProfiles());
				await t.app.open({ page, query: `safe=${p.safe}` });
				await t.until(`${tag}: the rail and its freshness line are drawn`, () => ['a', '.rail-fresh', 'button[aria-label="Account"]']
					.every((sel) => document.querySelector(`.rail ${sel}`)?.getClientRects().length), null, { timeout: 45000, hard: true });
				const f = await t.page.evaluate((corner) => {
					const rail = document.querySelector('.rail');
					const parts = [...rail.querySelectorAll('a, button, .rail-fresh')].filter((el) => el.getClientRects().length).map((el) => {
						const r = el.getBoundingClientRect();
						return { name: el.getAttribute('aria-label') ?? el.textContent.trim(), control: !el.matches('.rail-fresh'), x: r.left, y: r.top, r: r.right, b: r.bottom, w: r.width, h: r.height };
					});
					const controls = parts.filter((c) => c.control);
					return {
						h: innerHeight, side: document.documentElement.dataset.railSide, first: controls[0], last: controls.at(-1), count: controls.length,
						onTheCamera: parts.filter((c) => c.x < corner.r && c.r > corner.x && c.y < corner.b && c.b > corner.y).map((c) => c.name),
						smallest: Math.min(...controls.map((c) => Math.min(c.w, c.h))),
						fits: rail.scrollHeight <= rail.clientHeight + 1,
					};
				}, corner);
				const facts = JSON.stringify(f);
				await t.equal(`${tag}: nothing of the rail lies in the camera's corner`, f.onTheCamera.join(', '), '');
				await t.check(`${tag}: the five pages and every button fit without scrolling`, f.count === (['home', 'analytics'].includes(page) ? 9 : 8) && f.fits, facts);
				await t.check(`${tag}: every control keeps 38 pt or more`, f.smallest >= 38, facts);
				await t.check(`${tag}: the rail still uses its free end`, otherEnd(f), facts);
				if (['home', 'status'].includes(page)) await t.crop(`rail-camera-${p.name}-${page}`, '.rail', `${tag}: the rail beside the camera's corner`);
			});
		}
	},

	async 'phone poses: the rail shows the header freshness'(t) {
		const states = [
			{ name: 'live', data: () => homeAccounts(), header: /Updated/ },
			{ name: 'unavailable', data: () => ({ ...homeAccounts(), updatedAt: 'unknown' }), header: /Account data unavailable/ },
		];
		const poses = [POSE.duoFolded, POSE.duoFoldedSafari, POSE.duoFoldedTurned, POSE.duoFoldedTurnedLeft, POSE.duoOpenLandscape, POSE.iphoneLandscape, POSE.iphoneShortLandscape, POSE.iphoneToolbarLandscape];
		for (const st of states) for (const p of poses) {
			await t.step(`${p.name} ${st.name}`, async () => {
				const tag = `${p.name} ${st.name}`;
				await poseContext(t, p);
				await t.app.stub('/api/accounts/dashboard', st.data());
				await t.app.stub('/api/claude/desktop-profiles', homeProfiles());
				await t.app.open({ page: 'home', query: `safe=${p.safe}` });
				await t.until(`the header says ${st.header}`, (src) => new RegExp(src).test(document.querySelector('.topbar .status-line')?.textContent ?? ''), st.header.source, { timeout: 45000, hard: true });
				if (st.name === 'live') await t.until('the header has a reading time', () => !!document.querySelector('.topbar .status-line b'), null, { timeout: 15000 });
				const f = await t.page.evaluate(() => {
					const html = document.documentElement;
					const rail = document.querySelector('.rail');
					const fresh = rail?.querySelector('.rail-fresh');
					const box = (el) => { const r = el.getBoundingClientRect(); return { x: r.left, y: r.top, r: r.right, b: r.bottom, h: r.height }; };
					const header = document.querySelector('.topbar .status-line')?.textContent.replace(/\s+/g, ' ').trim() ?? '';
					if (!fresh || !fresh.getClientRects().length) return { chrome: html.dataset.chrome, header, shown: false };
					const controls = [...rail.querySelectorAll('a, button')].filter((c) => c.getClientRects().length);
					const fb = box(fresh);
					const words = fresh.innerText.replace(/\s+/g, ' ').trim();
					const tops = [];
					const walker = document.createTreeWalker(fresh, NodeFilter.SHOW_TEXT);
					for (let n = walker.nextNode(); n; n = walker.nextNode()) {
						const range = document.createRange();
						range.selectNodeContents(n);
						for (const r of range.getClientRects()) if (r.width > 0 && r.height > 0) tops.push(r.top);
					}
					const lines = tops.sort((a, b) => a - b).filter((y, i, a) => i === 0 || y - a[i - 1] > 4).length;
					const account = rail.querySelector('button[aria-label="Account"]');
					const safeBottom = parseFloat(getComputedStyle(html).getPropertyValue('--safe-bottom')) || 0;
					return {
						chrome: html.dataset.chrome, header, shown: true, label: fresh.getAttribute('aria-label'), words, fb, lines,
						clipped: fresh.scrollWidth > fresh.clientWidth + 0.5,
						rail: box(rail), reserve: parseFloat(getComputedStyle(html).getPropertyValue('--rail-reserve')) || 0,
						overlaps: controls.map(box).filter((c) => c.x < fb.r && c.r > fb.x && c.y < fb.b && c.b > fb.y).length,
						railFits: rail.scrollHeight <= rail.clientHeight + 1, h: innerHeight, safeBottom,
						account: account && box(account),
						smallest: Math.min(...controls.map((c) => Math.min(c.getBoundingClientRect().width, c.getBoundingClientRect().height))),
					};
				});
				const facts = JSON.stringify(f);
				await t.check(`${tag}: a rail layout`, f.chrome === 'rail', facts, { hard: true });
				await t.check(`${tag}: the rail shows a freshness line`, f.shown, facts, { hard: true });
				await t.equal(`${tag}: its name is the header's sentence`, f.label, f.header);
				await t.check(`${tag}: its words come from the header`, f.words.split(' ').every((w) => f.header.toLowerCase().includes(w.toLowerCase())), `${f.words} / ${f.header}`);
				if (st.name === 'unavailable') await t.equal(`${tag}: the rail says Unavailable`, f.words, 'Unavailable');
				await t.check(`${tag}: one line, nothing clipped`, f.lines === 1 && !f.clipped && f.fb.h <= 14, facts);
				await t.check(`${tag}: clear of the clock cluster`, f.fb.y >= Math.max(f.reserve, 0) + 8, facts);
				await t.check(`${tag}: inside the rail, off its buttons and above the bottom corner`, f.fb.x >= f.rail.x - 0.5 && f.fb.r <= f.rail.r + 0.5 && f.overlaps === 0 && f.fb.b <= f.h - 40, facts);
				await t.check(`${tag}: every rail control still fits without scrolling`, f.railFits, facts);
				await t.check(`${tag}: Account sits above the safe inset`, !!f.account && f.account.b <= f.h - f.safeBottom + 0.5 && f.account.y >= 0, facts);
				await t.check(`${tag}: the rail's touch targets keep their size (38 pt or more)`, f.smallest >= 38 - 0.5, facts);
				await t.crop(`rail-fresh-${p.name}-${st.name}`, '.rail', `${tag}: the rail with its freshness line`);
			});
		}
	},
};
