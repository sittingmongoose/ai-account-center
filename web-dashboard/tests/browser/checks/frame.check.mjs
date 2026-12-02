// The app frame (PLAN step 4, web-dashboard/leptos/src/frame.rs): one chrome around all five tabs at /app/<page>.
// The frame draws all five tabs itself and never loads the Slint dashboard: its dashboard controller
// (public/frame-dashboard.mjs) feeds Home and Accounts their views (home-page.check.mjs, accounts-frame.check.mjs).
// Analytics reads its own data (analytics-page.check.mjs, page-load.check.mjs). These check the navigation, the chrome in each format (the Duo's strip and
// band rules, with `?safe=t,r,b,l` giving the measured insets), the setting and the way back, and the offline copy.
// Sign-in has its own folder (../frame-signin): its limiter step closes this server's sign-in for 15 minutes.
// Status and Scoreboard read the kit's fixture home (scripts/status-fixture.mjs, scoreboard-fixture.mjs).

/** Tabs drawn here from the dashboard controller's views (dash.rs, public/frame-dashboard.mjs). */
const BRIDGED = new Set(['home', 'accounts']);
/** What each native tab shows once it has its data. */
const NATIVE = { status: '.status-grid, .q-card', home: '.home .hsec', scoreboard: '.page-title', accounts: '.ac-page .prov', analytics: '.ax-page' };
/** The dashboard's own header and tab bar probes: none may report inside the frame. */
const HEADER_PROBES = /^(nav|tab)-|^update-apps$|^status-(line|block)$/;
const NAV = { desk: '.chrome .nav a', phone: '.tabbar a', rail: '.rail > a', band: '.band-nav a' };
// The poses an installed app really gets (REAL-DEVICE-INFO.md; review U7): no top inset on the iPhone or the open Duo,
// the folded Duo turned with its strip on the right (the strip on the left has its own test below). The band layout
// (82 pt top inset) is kept as one pose: the frame still supports it if iOS ever puts the page under the band.
const FORMATS = [
	{ name: 'desktop', width: 1440, height: 900, safe: '0,0,0,0', mobile: false, chrome: 'desk' },
	{ name: 'iphone', width: 402, height: 812, safe: '0,0,34,0', mobile: true, chrome: 'phone' },
	{ name: 'duo-folded', width: 466, height: 678, safe: '0,84,34,0', mobile: true, duo: true, chrome: 'rail' },
	{ name: 'duo-folded-turned', width: 678, height: 466, safe: '0,84,34,0', mobile: true, duo: true, chrome: 'rail' },
	{ name: 'duo-open-upright', width: 669, height: 869, safe: '0,0,34,0', mobile: true, duo: true, chrome: 'phone' },
	{ name: 'duo-open-landscape', width: 951, height: 669, safe: '0,84,34,0', mobile: true, duo: true, chrome: 'rail' },
	{ name: 'band (not reached on iOS today)', width: 669, height: 951, safe: '82,0,34,0', mobile: true, chrome: 'band' },
];

/** The tab is on screen: one route shown with its data, and for the dashboard's tabs the controller started. */
async function routeShown(t, page) {
	await t.until(`${page} shown`, ({ bridged, native }) => {
		const shown = [...document.querySelectorAll('.route')].filter((r) => !r.hidden);
		if (shown.length !== 1 || !shown[0].querySelector(native)) return false;
		if (bridged) {
			const kitPage = new URLSearchParams(location.search).has('e2e');
			return !document.querySelector('iframe.slint-frame') &&
				(!kitPage || window.aacFrameDashboard?.state?.().authenticated === true);
		}
		return true;
	}, { page, bridged: BRIDGED.has(page), native: NATIVE[page] }, { timeout: 60000, hard: true });
}

async function openFrame(t, page, safe = '') {
	await t.goto(`/app/${page}?e2e${safe ? `&safe=${safe}` : ''}`, { settleMs: 300 });
	await t.until(`${page}: the frame is drawn, signed in`, () => !!document.querySelector('.shell') && !document.querySelector('.signin-page') && !document.querySelector('.boot-splash'), null, { timeout: 30000, hard: true });
	await routeShown(t, page);
}

const where = (t) => t.page.evaluate(() => ({ path: location.pathname, current: [...document.querySelectorAll('a[aria-current="page"]')].map((a) => a.getAttribute('href')) }));

/** Whether a point (dx, dy from a screen corner) clears that rounded corner (radius r, about 55 pt on the Duo) by `margin`. */
const cornerClear = (dx, dy, r = 55, margin = 12) => dx >= r || dy >= r || Math.hypot(r - dx, r - dy) <= r - margin;

/** The rail pose's geometry: the rail and its controls, the content, the first plate, toasts, and where the page's
 * first lines of text start. */
const railPose = () => {
	const box = (el) => { const r = el.getBoundingClientRect(); return { x: r.x, y: r.y, w: r.width, h: r.height, r: r.right, b: r.bottom }; };
	const rail = document.querySelector('.rail');
	const content = document.querySelector('main.content');
	const plate = document.querySelector('.route:not([hidden]) .plate');
	const texts = [];
	const walker = document.createTreeWalker(content, NodeFilter.SHOW_TEXT);
	while (texts.length < 60 && walker.nextNode()) {
		const n = walker.currentNode;
		if (!n.textContent.trim() || !n.parentElement?.checkVisibility?.()) continue;
		const range = document.createRange();
		range.selectNodeContents(n);
		// A Range rect is the font's box (20 px tall for a 16 px line), which reaches above both the CSS line box
		// and the painted glyphs. Trim only that half-leading from the top, from the computed line height; never
		// clip to the parent's box, so text that spills sideways out of its element into a corner still counts.
		const lh = parseFloat(getComputedStyle(n.parentElement).lineHeight);
		for (const r of range.getClientRects()) if (r.width > 0 && r.height > 0) {
			const trim = lh > 0 && r.height > lh ? (r.height - lh) / 2 : 0;
			texts.push({ x: r.x, y: r.y + trim, r: r.right, text: n.textContent.trim().slice(0, 24) });
		}
	}
	return {
		chrome: document.documentElement.dataset.chrome, side: document.documentElement.dataset.railSide || '', w: innerWidth, h: innerHeight,
		reserve: parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--rail-reserve')) || 0,
		rail: box(rail), controls: [...rail.querySelectorAll('a, button')].map(box), content: box(content), plate: plate ? box(plate) : null,
		toasts: box(document.querySelector('.toasts')), texts, scrollW: document.documentElement.scrollWidth,
	};
};

export const tests = {
	async 'frame: the tabs, the address and Back move together'(t) {
		await t.newContext({ viewport: { width: 1440, height: 900 }, serviceWorkers: 'block' });
		await t.app.signIn();
		await openFrame(t, 'status');
		await t.equal('desktop draws the header chrome', await t.page.evaluate(() => document.documentElement.dataset.chrome), 'desk');
		await t.equal('the header has the five tabs', await t.page.locator(NAV.desk).count(), 5);
		for (const page of ['home', 'analytics', 'accounts', 'scoreboard', 'status', 'accounts']) {
			await t.step(`to ${page}`, async () => {
				await t.page.click(`${NAV.desk}[href="/app/${page}"]`);
				await routeShown(t, page);
				const s = await where(t);
				await t.check(`${page}: the address and the marked tab follow`, s.path === `/app/${page}` && s.current.every((h) => h === `/app/${page}`) && s.current.length >= 1, JSON.stringify(s));
			});
		}
		await t.equal('no dashboard iframe for its two tabs', await t.page.locator('iframe.slint-frame').count(), 0);

		await t.page.evaluate(() => { window.aacFrameDashboard.__kitKept = 1; });
		await t.page.click(`${NAV.desk}[href="/app/status"]`);
		await routeShown(t, 'status');
		await t.page.click(`${NAV.desk}[href="/app/home"]`);
		await routeShown(t, 'home');
		await t.equal('the dashboard controller stays across tab changes', await t.page.evaluate(() => window.aacFrameDashboard.__kitKept || 0), 1);
		await t.check('Home is drawn by the frame from its own reads, with no Slint dashboard', await t.page.evaluate(() =>
			!document.querySelector('iframe.slint-frame') && !performance.getEntriesByType('resource').some((e) => /\/bridge\.js|ccs_account_dashboard/.test(e.name)) && document.querySelectorAll('.home .hsec').length > 0));

		await t.step('Back and Forward', async () => {
			await t.page.goBack();
			await routeShown(t, 'status');
			await t.page.goBack();
			await routeShown(t, 'accounts');
			await t.page.goForward();
			await routeShown(t, 'status');
			await t.page.goForward();
			await routeShown(t, 'home');
			await t.equal('Back and Forward end on Home', (await where(t)).path, '/app/home');
		});

		await t.step('no dashboard page is loaded behind the tabs', async () => {
			await t.page.click(`${NAV.desk}[href="/app/home"]`);
			await routeShown(t, 'home');
			await t.check('no dashboard iframe, no Slint probes, the controller started', await t.page.evaluate(() =>
				!document.querySelector('iframe.slint-frame') && !document.querySelector('.slint-host') && !window.__aacProbe && window.aacFrameDashboard?.state?.().started === true));
		});

		await t.step('toasts come from the dashboard controller', async () => {
			await t.page.click(`${NAV.desk}[href="/app/scoreboard"]`);
			await routeShown(t, 'scoreboard');
			// the old seam's message is not listened to any more; the controller's note is
			await t.page.evaluate(() => window.postMessage({ type: 'aac-content', kind: 'toast', toastKind: 'ok', title: 'Kit toast from a message', body: '', ms: 5000 }, location.origin));
			await t.page.evaluate(() => window.dispatchEvent(new CustomEvent('aac-dash', { detail: { key: 'toast', json: JSON.stringify({ kind: 'ok', title: 'Kit toast from the dashboard', body: '', ms: 5000 }) } })));
			await t.until('the dashboard toast shows over the Scoreboard', () => /Kit toast from the dashboard/.test(document.querySelector('.toasts')?.textContent || ''), null, { timeout: 5000 });
			await t.check('a posted message is ignored', !(await t.page.evaluate(() => /Kit toast from a message/.test(document.querySelector('.toasts')?.textContent || ''))));
		});

		await t.step('an address opens its tab', async () => {
			await openFrame(t, 'accounts');
			const s = await where(t);
			await t.check('/app/accounts opens Accounts & Settings', s.path === '/app/accounts' && s.current.includes('/app/accounts'), JSON.stringify(s));
		});
	},

	async 'frame: the rail follows the strip to either side, and the page clears the rounded corners'(t) {
		// The real Duo (REAL-DEVICE-INFO.md): its screen reports 466x678 in every pose, so it is known as the Duo; folded and
		// turned one way iOS puts the strip on the right, turned the other way on the LEFT (safe 0/0/34/84).
		const poses = [
			{ name: 'folded on its side, strip on the left', width: 678, height: 466, safe: '0,0,34,84', side: 'left', reserve: 12 },
			{ name: 'folded on its side, strip on the right', width: 678, height: 466, safe: '0,84,34,0', side: 'right', reserve: 12 },
			{ name: 'folded upright', width: 466, height: 678, safe: '0,84,34,0', side: 'right', reserve: 252 },
		];
		for (const p of poses) {
			await t.step(p.name, async () => {
				await t.newContext({ viewport: { width: p.width, height: p.height }, screen: { width: 466, height: 678 }, isMobile: true, hasTouch: true, deviceScaleFactor: 1, serviceWorkers: 'block' });
				await t.app.signIn();
				await openFrame(t, 'status', p.safe);
				const s = await t.page.evaluate(railPose);
				const label = p.name;
				await t.check(`${label}: the rail, on the ${p.side}`, s.chrome === 'rail' && s.side === p.side, `${s.chrome} ${s.side}`);
				await t.equal(`${label}: the rail starts ${p.reserve} px down (no status cluster in a sideways strip)`, s.reserve, p.reserve);
				const strip = p.side === 'left' ? [0, 84] : [s.w - 84, s.w];
				await t.check(`${label}: the rail and every control in it sit in the strip`, s.rail.x >= strip[0] - 0.5 && s.rail.r <= strip[1] + 0.5 && s.controls.length >= 8 && s.controls.every((c) => c.x >= strip[0] - 0.5 && c.r <= strip[1] + 0.5),
					`rail ${Math.round(s.rail.x)}-${Math.round(s.rail.r)}; controls ${s.controls.map((c) => `${Math.round(c.x)}-${Math.round(c.r)}`).join(' ')}`);
				if (p.side === 'left') {
					await t.check(`${label}: the page starts at the rail, with no left gutter`, s.content.x >= s.rail.r - 0.5 && !!s.plate && s.plate.x - s.rail.r <= 16 && Math.abs(s.content.r - s.w) < 1,
						`rail ends ${Math.round(s.rail.r)}, content ${Math.round(s.content.x)}-${Math.round(s.content.r)}, first plate at ${s.plate && Math.round(s.plate.x)}`);
					await t.check(`${label}: toasts keep clear of the rail`, s.toasts.x >= s.rail.r - 0.5 && s.toasts.r <= s.w + 0.5, `toasts ${Math.round(s.toasts.x)}-${Math.round(s.toasts.r)}`);
					await t.page.click('.rail button[aria-label="Account"]');
					const menu = await t.page.evaluate(() => { const r = document.querySelector('.acct-menu').getBoundingClientRect(); return { x: r.x, r: r.right }; });
					await t.check(`${label}: the account menu opens beside the rail, not under it`, menu.x >= s.rail.r - 0.5 && menu.r <= s.w + 0.5, `menu ${Math.round(menu.x)}-${Math.round(menu.r)}`);
					await t.page.keyboard.press('Escape');
				} else {
					await t.check(`${label}: the page stops at the rail`, s.content.r <= s.rail.x + 0.5, `content ends ${Math.round(s.content.r)}, rail starts ${Math.round(s.rail.x)}`);
				}
				// The screen corner beside the page: top left with the strip on the right, top right with it on the left.
				const near = p.side === 'left'
					? s.texts.filter((r) => r.r > s.w - 60 && r.y < 60).map((r) => ({ ...r, dx: s.w - r.r, dy: r.y }))
					: s.texts.filter((r) => r.x < 60 && r.y < 60).map((r) => ({ ...r, dx: r.x, dy: r.y }));
				await t.check(`${label}: the page's first lines clear the 55 pt rounded corner by 12 pt`, near.every((r) => cornerClear(r.dx, r.dy)),
					near.map((r) => `"${r.text}" at ${Math.round(r.dx)},${Math.round(r.dy)}`).join('; ') || 'no text near the corner');
				await t.check(`${label}: no sideways scroll`, s.scrollW <= s.w + 1, `${s.scrollW} > ${s.w}`);
				// A pinned thread's sheet ends at the rail: never under the strip, its clock or the camera (review U1).
				// The pin is required: without it the check fails, it does not pass silently (review L4). The first
				// pose's page can draw before the server's first pin collect and the next status poll (10 s), so wait
				// for the row rather than race that first paint (the kit seeds the pin: kit-pins.mjs).
				const pin = await t.page.waitForSelector('.c2-row', { timeout: 20000 }).catch(() => null);
				await t.check(`${label}: a pinned thread to open`, !!pin);
				if (pin) {
					await t.page.click('.c2-row');
					await t.page.waitForSelector('.sheet-host .sheet', { timeout: 5000 });
					const sheet = await t.page.evaluate(() => {
						const r = document.querySelector('.sheet-host .sheet').getBoundingClientRect();
						const c = document.querySelector('.sheet-host .sheet-close')?.getBoundingClientRect();
						return { x: r.x, r: r.right, y: r.y, close: c ? { x: c.x, r: c.right, y: c.y } : null };
					});
					const inside = p.side === 'left' ? sheet.x >= s.rail.r - 0.5 : sheet.r <= s.rail.x + 0.5;
					await t.check(`${label}: the sheet and its close button stay beside the rail`, inside && (!sheet.close || (p.side === 'left' ? sheet.close.x >= s.rail.r : sheet.close.r <= s.rail.x)) && sheet.y >= 28,
						JSON.stringify(sheet));
					await t.page.keyboard.press('Escape');
				}
			});
		}
	},

	async 'frame: a newer build on the server is offered, never forced over a note'(t) {
		await t.newContext({ viewport: { width: 1440, height: 900 }, serviceWorkers: 'block' });
		await t.app.signIn();
		await openFrame(t, 'status');
		// The server now serves another build of the page (review U2): its runtime address names another id.
		const html = await t.page.evaluate(async () => (await fetch('/app/status', { cache: 'no-store' })).text());
		await t.page.route((u) => new URL(u).pathname === '/app/status', (r) => r.fulfill({ status: 200, contentType: 'text/html', body: html.replace(/\/pkg\/[A-Za-z0-9_-]+\//g, '/pkg/kitnewbuild01/') }));
		const note = await t.page.$('textarea.note');
		await t.check('a note box to type in', !!note);
		await note.focus();
		await t.page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
		await t.until('the frame offers the new version', () => !!document.querySelector('.new-build'), null, { timeout: 8000 });
		await t.check('and did not reload over the note', await t.page.evaluate(() => document.activeElement?.matches('textarea.note') === true));
		await t.page.click('.new-build button[aria-label="Later"]');
		await t.until('Later puts it away', () => !document.querySelector('.new-build'), null, { timeout: 3000 });
		await t.page.click('.chrome .select-btn[aria-label="Account"]');
		await t.check('the account menu has Reload app', await t.page.locator('.acct-menu .menu-item', { hasText: 'Reload app' }).count() === 1);
	},

	async 'frame: each format draws its own chrome, and the Duo keeps its strip and band rules'(t) {
		for (const f of FORMATS) {
			for (const page of ['status', 'home', 'analytics']) {
				await t.step(`${f.name} ${page}`, async () => {
					await t.newContext({ viewport: { width: f.width, height: f.height }, ...(f.duo ? { screen: { width: 466, height: 678 } } : {}), isMobile: f.mobile, hasTouch: f.mobile, deviceScaleFactor: 1, serviceWorkers: 'block' });
					await t.app.signIn();
					await openFrame(t, page, f.safe);
					const label = `${f.name} ${page}`;
					const s = await t.page.evaluate(({ nav, safe }) => {
						const [st, sr, sb] = safe.split(',').map(Number);
						const box = (el) => { const r = el.getBoundingClientRect(); return { x: r.x, y: r.y, w: r.width, h: r.height, r: r.right, b: r.bottom }; };
						const visible = (el) => { const r = el.getBoundingClientRect(); return r.width > 0 && r.height > 0 && getComputedStyle(el).visibility !== 'hidden'; };
						const tabs = [...document.querySelectorAll(nav)].filter(visible).map(box);
						const main = document.querySelector('main.content');
						// The content area ends above the home indicator in the rail and band (its bottom padding).
						const cs = getComputedStyle(main);
						const content = { ...box(main), pad: parseFloat(cs.paddingBottom) || 0, padL: parseFloat(cs.paddingLeft) || 0, padT: parseFloat(cs.paddingTop) || 0 };
						const iframe = document.querySelector('.route:not([hidden]) iframe.slint-frame');
						const railTools = [...document.querySelectorAll('.rail a, .rail button')].filter(visible).map(box);
						const reserve = parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--rail-reserve')) || 0;
						// Every point of the top band: what a tap there would land on.
						const tappable = 'a, button, input, select, textarea, label, summary, iframe, [role="button"], [tabindex]';
						const inBand = [];
						if (st >= 60) for (let y = 1; y < st; y += 6) for (let x = 2; x < innerWidth; x += 12) {
							const el = document.elementFromPoint(x, y);
							const hit = el && el.closest(tappable);
							if (hit) inBand.push(`${hit.tagName.toLowerCase()}.${hit.className} at ${x},${y}`);
						}
						// The visible tabs are on top where they are drawn (nothing, the iframe included, lies over them).
						const covered = [...document.querySelectorAll(nav)].filter(visible).filter((a) => {
							const r = a.getBoundingClientRect();
							const el = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2);
							return !el || !a.contains(el);
						}).map((a) => a.getAttribute('href'));
						// How tall each tab is to a tap: the rows above and below its drawn pill that still land on it.
						const reach = [...document.querySelectorAll(nav)].filter(visible).map((a) => {
							const r = a.getBoundingClientRect();
							const on = (y) => { const el = document.elementFromPoint(r.x + r.width / 2, y); return !!el && a.contains(el); };
							let top = r.y, bottom = r.bottom - 1;
							while (top > 0 && on(top - 1)) top--;
							while (bottom < innerHeight - 1 && on(bottom + 1)) bottom++;
							return bottom + 1 - top;
						});
						return { chrome: document.documentElement.dataset.chrome, w: innerWidth, h: innerHeight, st, sr, sb, tabs, content, iframe: iframe ? box(iframe) : null, railTools, reserve, inBand: inBand.slice(0, 6), bandCount: inBand.length, covered, reach, scrollW: document.documentElement.scrollWidth };
					}, { nav: NAV[f.chrome], safe: f.safe });
					await t.equal(`${label}: chrome`, s.chrome, f.chrome);
					const minTab = f.mobile ? 44 : 30;
					await t.check(`${label}: the five tabs inside the window, big enough to tap`, s.tabs.length === 5 && s.tabs.every((r, i) => r.x >= -0.5 && r.r <= s.w + 0.5 && r.y >= -0.5 && r.b <= s.h + 0.5 && s.reach[i] >= minTab - 0.5),
						s.tabs.map((r, i) => `${Math.round(r.x)},${Math.round(r.y)} ${Math.round(r.w)}x${Math.round(r.h)} (taps ${Math.round(s.reach[i])} px tall)`).join('; '));
					await t.check(`${label}: no tab is covered`, s.covered.length === 0, s.covered.join(', '));
					await t.check(`${label}: no sideways scroll`, s.scrollW <= s.w + 1, `${s.scrollW} > ${s.w}`);
					if (page === 'analytics') {
						// every tab is drawn here, and Analytics reads its own data: no dashboard is on screen
						await t.check(`${label}: Analytics is drawn here, the dashboard stays hidden`, !s.iframe, s.iframe ? 'the dashboard iframe is on screen' : '');
					}
					if (f.chrome === 'rail') {
						const strip = s.w - s.sr;
						await t.check(`${label}: every rail control inside the ${s.sr} px strip, below the clock`, s.railTools.length >= 8 && s.railTools.every((r) => r.x >= strip - 0.5 && r.r <= s.w + 0.5 && r.h >= 44 - 0.5 && r.y >= s.reserve - 0.5),
							s.railTools.map((r) => `${Math.round(r.x)},${Math.round(r.y)} ${Math.round(r.w)}x${Math.round(r.h)}`).join('; '));
						const right = (s.iframe || s.content).r;
						await t.check(`${label}: the page stops at the strip`, right <= strip + 0.5, `content ends at ${Math.round(right)}, strip starts at ${strip}`);
					}
					if (f.chrome === 'band') {
						await t.check(`${label}: nothing tappable in the ${s.st} px band`, s.bandCount === 0, s.inBand.join('; '));
						await t.check(`${label}: the tab row starts below the band`, s.tabs.every((r) => r.y >= s.st - 0.5), s.tabs.map((r) => Math.round(r.y)).join(', '));
						const top = (s.iframe || s.content).y;
						await t.check(`${label}: the page starts below the tab row`, top >= Math.max(...s.tabs.map((r) => r.b)) - 0.5, `page top ${Math.round(top)}`);
					}
					if (f.chrome === 'phone') {
						await t.check(`${label}: the tab bar clears the home indicator`, s.tabs.every((r) => r.b <= s.h - s.sb + 0.5), s.tabs.map((r) => Math.round(r.b)).join(', '));
					}
				});
			}
		}
	},

	async 'frame: / serves the frame, and every classic address and a stored classic choice land on it'(t) {
		await t.newContext({ viewport: { width: 1440, height: 900 }, serviceWorkers: 'block' });
		await t.app.signIn();
		const origin = new URL(t.run.baseURL).origin;
		const authReadPaths = ['/api/auth/session', '/api/auth/devices'];
		const authReadPath = (request) => {
			const url = new URL(request.url());
			return url.origin === origin && request.method() === 'GET' ? url.pathname : null;
		};
		const pendingAuthReads = new Set();
		t.page.on('request', (request) => {
			if (authReadPaths.includes(authReadPath(request))) pendingAuthReads.add(request);
		});
		const forgetRead = (request) => pendingAuthReads.delete(request);
		t.page.on('requestfinished', forgetRead);
		t.page.on('requestfailed', forgetRead);
		const finishRead = async (request) => {
			const response = await request.response();
			await response?.finished();
		};
		const redirect = async (address, destination, settleMs) => {
			await Promise.all([...pendingAuthReads].map(finishRead));
			const settingsReads = destination === 'accounts' ? authReadPaths.map((path) =>
				t.page.waitForRequest((request) => authReadPath(request) === path, { timeout: 15000 }).then(finishRead)
			) : [];
			await Promise.all([...settingsReads, t.goto(address, { settleMs })]);
		};
		await t.step('/ is the frame page itself, not a page that sends the browser on', async () => {
			const r = await t.page.evaluate(async () => {
				const res = await fetch('/', { credentials: 'same-origin', redirect: 'manual' });
				const html = await res.text();
				return { status: res.status, frame: /\/pkg\/[a-f0-9]{12}\/aac_web\.js/.test(html), canvas: html.includes('id="canvas"') || html.includes('bridge.js') };
			});
			await t.check('/ answers 200 with the frame page', r.status === 200 && r.frame && !r.canvas, JSON.stringify(r));
		});
		await t.step('every classic address opens its tab at its /app address', async () => {
			for (const [from, page] of [['/', 'home'], ['/login', 'home'], ['/analytics', 'analytics'], ['/accounts', 'accounts'], ['/accounts/claude', 'accounts'], ['/status', 'status'], ['/scoreboard', 'scoreboard'], ['/?view=scoreboard', 'scoreboard'], ['/?view=accounts&e2e', 'accounts'], ['/?classic=1', 'home'], ['/?content=1', 'home'], ['/home', 'home'], ['/settings', 'accounts']]) {
				// Let the page this address leaves finish starting (its own reads and modules): the browser cancels whatever
				// is still in flight when the next document commits, and this test is about the redirect, not that race.
				await t.page.waitForLoadState('networkidle', { timeout: 5000 }).catch(() => {});
				await redirect(from, page, 200);
				await t.until(`${from} opens /app/${page}`, (p) => location.pathname === `/app/${p}` && !/[?&](view|classic|content)=/.test(location.search), page, { timeout: 15000 });
				await routeShown(t, page);
			}
			// recheck L2: the #fragment survives the move to /app/<tab>; a tab change then starts without one
			for (const [from, page, search, hash] of [['/status?e2e#kept-frag', 'status', '?e2e', '#kept-frag'], ['/?view=analytics#a%20b', 'analytics', '', '#a%20b']]) {
				await redirect(from, page, 200);
				await t.until(`${from} keeps its fragment at /app/${page}`, ([p, q, h]) => location.pathname === `/app/${p}` && location.search === q && location.hash === h, [page, search, hash], { timeout: 15000 });
				await routeShown(t, page);
			}
			await t.page.click('.chrome .nav a[href="/app/home"]');
			await t.until('a tab change drops the fragment', () => location.pathname === '/app/home' && location.hash === '', null, { timeout: 15000 });
			const manifest = await t.page.evaluate(async () => (await (await fetch('/manifest.webmanifest')).json()).start_url);
			await t.equal('the installed app starts at /, which is the frame', manifest, '/');
		});
		await t.step('a device that chose the classic app lands on the frame', async () => {
			await t.page.evaluate(() => localStorage.setItem('aac-frame', 'classic'));
			await redirect('/', 'home', 1200);
			await t.until('a stored classic choice opens the frame', () => location.pathname === '/app/home' && !!document.querySelector('.shell'), null, { timeout: 15000, hard: true });
			await t.check('no classic canvas or bridge anywhere', await t.page.evaluate(() => !document.querySelector('#canvas') && !performance.getEntriesByType('resource').some((e) => /bridge\.js|ccs_account_dashboard/.test(e.name))));
			await t.page.click('.chrome .select-btn[aria-label="Account"]');
			await t.check('the account menu offers no classic app', await t.page.evaluate(() => ![...document.querySelectorAll('.acct-menu .menu-item')].some((b) => /Classic/.test(b.textContent))));
		});
		await t.noFailedRequests('requests across the classic redirects');
	},

	async 'frame: the installed app opens offline from the service worker'(t) {
		await t.newContext({ viewport: { width: 402, height: 874 }, isMobile: true, hasTouch: true, deviceScaleFactor: 1 });
		await t.app.signIn();
		await openFrame(t, 'status');
		await t.until('the service worker controls the frame', () => !!navigator.serviceWorker?.controller, null, { timeout: 20000 });
		// Under the worker, as the installed app uses it: the frame stores each tab's page and the start page (/, the
		// frame page too) 4 s after it starts.
		await t.goto('/', { settleMs: 2500 });
		await openFrame(t, 'status');
		await t.page.waitForTimeout(6000);
		await t.context.setOffline(true);
		try {
			await t.page.goto(new URL('/', t.run.baseURL).href).catch(() => {});
			await t.until('offline, the start page opens the frame', () => location.pathname === '/app/home' && !!document.querySelector('.shell, .signin-page'), null, { timeout: 30000 });
			const s = await t.page.evaluate(() => ({ text: document.body.innerText.slice(0, 400), frame: !!document.querySelector('.signin-page, .shell') }));
			await t.check('offline: the frame is drawn from the stored copy, not the worker\'s fallback', s.frame && !/has not been downloaded/.test(s.text), s.text.replace(/\s+/g, ' ').slice(0, 160));
		} finally {
			await t.context.setOffline(false);
		}
		// Offline, the sign-in check's two calls fail: that is the offline page's cue, so only those are allowed.
		await t.noConsoleErrors('offline: no console errors but the two offline calls', { allow: [/ERR_INTERNET_DISCONNECTED/] });
		await t.app.provokedRequests([/\/api\/auth\/(setup|check)$/], 'the sign-in reads made while offline');
	},
};
