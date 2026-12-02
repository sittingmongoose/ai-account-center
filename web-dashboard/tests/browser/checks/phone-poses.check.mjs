// The production phone pass's layout misses (2026-12-02-audit DEVICE-PROD.md) at the real poses: iPhone portrait and
// landscape, the Duo open upright (669x869) and open on its side (951x669), plus the folded rails.
//   M3: Scoreboard "By model and effort" two cards across: each model heading spans the row above its own efforts.
//   M4: the same table in the wide layout fits its card with no clipped word; past the card it scrolls with the
//       Model and effort column held at the left.
//   M5: an open Status thread sheet reaches the screen's bottom; nothing unscrimmed paints over the page or the rail.
//   Lead items: an empty meter cell says "Not reported" after a good read, "Unavailable" after a failed one (and the
//   legend says what Not reported means); the rail layouts show
//   the header's freshness words.
// Synthetic data only, answered in the page.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { homeAccounts, homeProfiles } from '../home-fixture.mjs';

const LEPTOS = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../leptos');
const fixture = (name) => JSON.parse(fs.readFileSync(path.join(LEPTOS, 'fixtures', name), 'utf8'));
const DUO_SCREEN = { width: 466, height: 678 };

const POSE = {
	iphonePortrait: { name: 'iphone-portrait', w: 402, h: 812, safe: '0,0,34,0', duo: false },
	iphoneLandscape: { name: 'iphone-landscape', w: 874, h: 402, safe: '0,62,21,62', duo: false },
	duoFolded: { name: 'duo-folded', w: 466, h: 678, safe: '0,84,34,0', duo: true },
	duoFoldedTurned: { name: 'duo-folded-turned', w: 678, h: 466, safe: '0,84,34,0', duo: true },
	duoOpenUpright: { name: 'duo-open-upright', w: 669, h: 869, safe: '0,0,34,0', duo: true },
	duoOpenLandscape: { name: 'duo-open-landscape', w: 951, h: 669, safe: '0,84,34,0', duo: true },
};

async function poseContext(t, p) {
	await t.newContext({
		viewport: { width: p.w, height: p.h }, ...(p.duo ? { screen: DUO_SCREEN } : {}),
		isMobile: true, hasTouch: true, deviceScaleFactor: 1, serviceWorkers: 'block',
	});
}

// ---------- Scoreboard: a production-shaped board (five jobs, a model with three efforts, long verdict words) ----------

const JOBS = [
	{ id: 'plan', label: 'Planning wizard' }, { id: 'build', label: 'Build' }, { id: 'fix', label: 'Fix round' },
	{ id: 'tests', label: 'Tests' }, { id: 'research', label: 'Research report' },
];
const cell = (verdict, word, sub) => ({ verdict, word, sub });
const NED = (runs) => cell('not-enough-data', 'Not enough data', [`${runs} runs`, 'needs 5']);
const FEW = (runs) => cell('not-enough-data', `${runs} run${runs === 1 ? '' : 's'}`, ['needs 5']);
/** One by-model row cloned from the golden fixture's first row, with this key, label, effort and cells. */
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
function prodBoard(extraJobs = 0) {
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
		row(base, 'openai/gpt-6.1-sol|codex|high', 'Sol 6.1', 'high', 33, { fix: cell('recommended', 'Recommended', ['10 of 14']) }, 'openai'),
	].map((m) => ({ ...m, cells: fill(m.cells) }));
	const keys = {
		[models[0].key]: K('anthropic', 0, 2, 2), [models[1].key]: K('anthropic', 0, 3, 9), [models[2].key]: K('anthropic', 0, 4, 820),
		[models[3].key]: K('anthropic', 1, 4, 5), [models[4].key]: K('deepseek', 3, 6, 143), [models[5].key]: K('deepseek', 3, 4, 69),
		[models[6].key]: K('openai', 4, 4, 33),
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

/** Every model heading in the two-across (or one-column) list against its own effort cards. */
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

// ---------- Status: the pinned-thread sheet ----------

async function openStatus(t, p) {
	const design = { ...fixture('status-design-view.json'), spendByStream: fixture('spend-by-stream.json'), generatedAt: new Date().toISOString() };
	await t.app.signIn();
	await t.page.route((u) => new URL(u).pathname === '/api/status', (r) => r.fulfill({ json: design }));
	await t.page.route((u) => new URL(u).pathname === '/api/status/answers', (r) => r.fulfill({ json: { results: [] } }));
	await t.page.route((u) => new URL(u).pathname.startsWith('/api/status/files/'), (r) => r.fulfill({ status: 404, body: '' }));
	await t.goto(`/app/status?e2e&safe=${p.safe}`, { settleMs: 300 });
	await t.page.waitForSelector('#cards');
}

/** What paints at the bottom 80 px of the screen and over the rail's Account button while a sheet is open. */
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
	// WebKit clips a fixed overlay to any fixed ancestor's overflow box (Chromium does not), so on iOS a locked page
	// whose box ends above the screen's bottom cut the sheet, its scrim and the rail there (M5).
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
		for (const p of [POSE.iphonePortrait, POSE.iphoneLandscape, POSE.duoOpenUpright]) {
			await t.step(p.name, async () => {
				await poseContext(t, p);
				await openBoard(t, p, prodBoard());
				const facts = await t.page.evaluate(listOrder);
				await t.check(`${p.name}: the list layout shows`, !!facts, 'the .sb-models list is hidden at this pose', { hard: true });
				await t.check(`${p.name}: the grouped list has model headings`, facts.models.length >= 2, JSON.stringify(facts));
				for (const m of facts.models) {
					const where = JSON.stringify(m);
					await t.check(`${p.name}: ${m.name} heading spans the list from its left edge`, Math.abs(m.left - facts.listLeft) <= 1 && Math.abs(m.right - facts.listRight) <= 1, where);
					await t.check(`${p.name}: ${m.name} efforts all sit below its heading`, m.rows.length > 0 && m.rows.every((r) => r.top >= m.bottom - 1), where);
					// (The selected card sits 8 px in.)
					await t.check(`${p.name}: ${m.name} first effort starts at the left`, Math.abs(m.rows[0].left - facts.listLeft) <= 9, where);
					// Reading order: each effort is right of the one before on its line, or on a later line.
					await t.check(`${p.name}: ${m.name} efforts read in order`, m.rows.every((r, i) => i === 0 || r.top > m.rows[i - 1].top + 1 || r.left > m.rows[i - 1].left + 1), where);
					// The next model's card never shares a line with this model's last effort.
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
			// Every word's box lies inside the card's visible area.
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
		// A part stays on one line unless it is wider than its whole column (then it wraps inside, never clipped).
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
		await t.page.evaluate(() => document.querySelector('.sb-matrix').scrollIntoView({ block: 'start' }));
		await t.page.waitForTimeout(150);
		await t.shot('m4-duo-open-landscape', 'M4 Duo open landscape: the five-job table fits its card');

		// Past the card (nine jobs) the table scrolls sideways and keeps each row's name in view.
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
				// As on the phone: scrolled down to the last threads, then a tap on one.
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
				// A healthy row (status ok) whose provider sent no 5-hour window: Not reported.
				await t.check(`${p.name}: the healthy Codex row's absent 5-hour cell says Not reported`, codex.length === 1 && /Not reported$/.test(codex[0].text), JSON.stringify(codex));
				// A row whose refresh failed (status error, only a 5-hour reading kept): its missing Weekly is Unavailable.
				const failed = cells.filter((c) => c.row === 'claude:max-e');
				await t.check(`${p.name}: the failed-refresh Claude row's missing Weekly cell says Unavailable`, failed.some((c) => /Weekly\s*Unavailable$/.test(c.text)), JSON.stringify(failed));
				await t.check(`${p.name}: no cell of the failed-refresh row says Not reported`, failed.every((c) => !/Not reported/.test(c.text)), JSON.stringify(failed));
				const healthy = cells.filter((c) => c.row !== 'claude:max-e');
				await t.check(`${p.name}: every other empty cell (all on good reads) says Not reported`, healthy.length > 0 && healthy.every((c) => /Not reported$/.test(c.text)), JSON.stringify(healthy));
				await t.check(`${p.name}: no empty cell draws a track`, cells.every((c) => !c.track), JSON.stringify(cells));
				await t.page.click('.hlegend button');
				await t.text('.hpop', /Not reported\s*the provider sends no reading for this window on this account/);
				await t.shot(`not-reported-${p.name}`, `${p.name}: Home with Not reported and Unavailable cells and the legend open`);
			});
		}
	},

	// DEVICE-PROD M1 on Accounts: tapping an account card's body opens Details through the native details view. Opt in
	// with --set homeDetails=1: it reads the kit server's own (temporary-home) accounts, unstubbed, like
	// home-server-view's Home Details check.
	async 'phone poses: an Accounts card opens Details'(t) {
		if (t.args.homeDetails !== '1') return;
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

	async 'phone poses: the rail shows the header freshness'(t) {
		for (const p of [POSE.duoFolded, POSE.duoFoldedTurned, POSE.duoOpenLandscape, POSE.iphoneLandscape]) {
			await t.step(p.name, async () => {
				await poseContext(t, p);
				await t.app.stub('/api/accounts/dashboard', homeAccounts());
				await t.app.stub('/api/claude/desktop-profiles', homeProfiles());
				await t.app.open({ page: 'home', query: `safe=${p.safe}` });
				await t.until('Home drew its rows', () => document.querySelectorAll('.route:not([hidden]) .hrow').length >= 5, null, { timeout: 45000, hard: true });
				await t.until('the header has a reading time', () => !!document.querySelector('.topbar .status-line b'), null, { timeout: 15000 });
				const f = await t.page.evaluate(() => {
					const html = document.documentElement;
					const rail = document.querySelector('.rail');
					const fresh = rail?.querySelector('.rail-fresh');
					const box = (el) => { const r = el.getBoundingClientRect(); return { x: r.left, y: r.top, r: r.right, b: r.bottom }; };
					const header = document.querySelector('.topbar .status-line')?.textContent.replace(/\s+/g, ' ').trim() ?? '';
					if (!fresh || !fresh.getClientRects().length) return { chrome: html.dataset.chrome, header, shown: false };
					const controls = [...rail.querySelectorAll('a, button')].map(box);
					const fb = box(fresh);
					const words = fresh.innerText.replace(/\s+/g, ' ').trim();
					return {
						chrome: html.dataset.chrome, header, shown: true, label: fresh.getAttribute('aria-label'), words, fb,
						rail: box(rail), reserve: parseFloat(getComputedStyle(html).getPropertyValue('--rail-reserve')) || 0,
						overlaps: controls.filter((c) => c.x < fb.r && c.r > fb.x && c.y < fb.b && c.b > fb.y).length,
						railFits: rail.scrollHeight <= rail.clientHeight + 1, h: innerHeight,
					};
				});
				await t.check(`${p.name}: a rail layout`, f.chrome === 'rail', JSON.stringify(f), { hard: true });
				await t.check(`${p.name}: the rail shows a freshness line`, f.shown, JSON.stringify(f), { hard: true });
				await t.equal(`${p.name}: its name is the header's sentence`, f.label, f.header);
				await t.check(`${p.name}: its words come from the header`, f.words.split(' ').every((w) => f.header.includes(w)), `${f.words} / ${f.header}`);
				await t.check(`${p.name}: clear of the clock cluster`, f.fb.y >= Math.max(f.reserve, 0) + 8, JSON.stringify(f));
				await t.check(`${p.name}: inside the rail, off its buttons and above the bottom corner`, f.fb.x >= f.rail.x - 0.5 && f.fb.r <= f.rail.r + 0.5 && f.overlaps === 0 && f.fb.b <= f.h - 40, JSON.stringify(f));
				await t.check(`${p.name}: every rail control still fits without scrolling`, f.railFits, JSON.stringify(f));
				await t.crop(`rail-fresh-${p.name}`, '.rail', `${p.name}: the rail with its freshness line`);
			});
		}
	},
};
