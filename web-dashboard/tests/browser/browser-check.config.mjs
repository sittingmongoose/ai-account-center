// browser-check config for the AAC web dashboard (the Leptos app frame, compiled to WebAssembly).
// Serves this checkout's dist/ (the native launcher in dist/native + dist/ui) with an empty temporary CCS_HOME (never the real one); pages
// open at /app/<tab>?e2e, which keeps the controllers' last views on window for the checks to read.
//   browser-check run web-dashboard/tests/browser/checks
//   browser-check run web-dashboard/tests/browser/checks --set home=/tmp/fixture-home   (a prepared CCS_HOME, copied)
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { assertSafeRealPinsOutputDir } from './real-pins-guard.mjs';
import { startRustBuilder } from './rust-home-builder.mjs';

export default (ctx) => {
	const root = ctx.args.repo ? path.resolve(ctx.args.repo) : path.resolve(ctx.configDir, '..', '..', '..');
	const rustOwned = !!ctx.args.rustOwned && ctx.args.rustOwned !== '0';
	const rustHomeFed = !!ctx.args.rustHomeFed && ctx.args.rustHomeFed !== '0';
	// The fixture servers answer the served view by default (the native builder below); `--set rustHome=0` is the
	// switched-off page. Every run needs the service binary: `RUST_SERVICE_BINARY`, or `dist/native/aac-http`.
	const rustHome = ctx.args.rustHome !== '0';
	// The shipped product is the native launcher; the historical dist/ccs.js front door was deleted with src/.
	const cut = true;
	const cli = path.join(root, 'dist', 'native', process.platform === 'win32' ? 'ai-account-center.exe' : 'ai-account-center');
	if (!fs.existsSync(cli) || !fs.existsSync(path.join(root, 'dist', 'ui', 'app', 'index.html'))) {
		throw new Error(`no built native dashboard in ${root}/dist: run bun run build on a Rust build host (Nas1 or the 1070ti; never the VM), or copy a built dist/ (see web-dashboard/tests/browser/README.md)`);
	}
	if (ctx.fleet) throw new Error('--host: the dashboard listens on 127.0.0.1 and setup is loopback-only, so a browser on another machine can\'t use it. Run from a checkout on that machine.');
	const rustBinary = path.resolve(String(ctx.args.rustBinary || process.env.RUST_SERVICE_BINARY || path.join(root, 'dist', 'native', 'aac-http')));
	if (rustHome && !fs.existsSync(rustBinary)) throw new Error(`rustHome: no aac-http binary at ${rustBinary} (set RUST_SERVICE_BINARY, or build it on a build host: cargo build --release --locked -p aac-http; --set rustHome=0 leaves GET /api/views/home to the server under test)`);
	let builder = null;
	/** Per page: the Home inputs a check stubbed (path -> JSON). */
	const homeStubs = new WeakMap();
	const HOME_INPUTS = new Set(['/api/accounts/dashboard', '/api/claude/desktop-profiles', '/api/antigravity/profiles']);
	return {
		name: 'aac',
		async setup() {
			if (ctx.args.realPins) assertSafeRealPinsOutputDir(ctx.dir);
			const home = path.join(ctx.dir, 'home');
			if (ctx.args.home) {
				const src = path.resolve(ctx.args.home);
				const inside = (dir, root) => { const r = path.relative(root, dir); return !r.startsWith('..') && !path.isAbsolute(r); };
				if (inside(src, os.homedir()) && !inside(src, os.tmpdir())) throw new Error('home= must be a fixture folder outside your real home (temp folders are fine)');
				fs.cpSync(src, home, { recursive: true });
			} else fs.mkdirSync(home, { recursive: true });
			if (ctx.args.homeDetails === '1') {
				const root = path.join(home, '.ccs');
				fs.mkdirSync(root, { recursive: true, mode: 0o700 });
				fs.writeFileSync(path.join(root, 'account-usage-accounts.json'), JSON.stringify({
					version: 2,
					accounts: [{ id: 'cursor:usage', provider: 'cursor', platform: 'ubuntu', label: 'Fixture Cursor', credential: { kind: 'discover' } }],
				}), { mode: 0o600, flag: 'wx' });
			}
			// The Status tab reads agent reports from the share by default. Here it reads a fixture in the temporary home
			// (scripts/status-fixture.mjs: 9 open cards, 2 answered, threads, streams and option media), its answers go to
			// that home's store, and the doorbell is off, so a test answer never reaches a real thread.
			const reports = path.join(home, 'agent-reports');
			// Opt-in real data for Status comparisons: `--set reports=<copy of the reports share>` (and `registry=<copy of
			// the pm-mail registry>`) are copied into this run's temporary home, so the server reads and writes only the
			// copy (it writes reader receipts beside the reports). `--set realPins=1` below adds the real T3 pins.
			if (ctx.args.reports) {
				fs.cpSync(path.resolve(String(ctx.args.reports)), reports, { recursive: true });
				if (ctx.args.registry) fs.cpSync(path.resolve(String(ctx.args.registry)), path.join(reports, 'pm-mail-registry'), { recursive: true });
			}
			// The other machines' pins come over ssh. Its config's `Include ~/...` lines resolve against HOME, so the real
			// ~/.ssh is linked into the temporary home; nothing else of the real home is.
			if (ctx.args.realPins && !fs.existsSync(path.join(home, '.ssh'))) fs.symlinkSync(path.join(os.homedir(), '.ssh'), path.join(home, '.ssh'));
			if (!fs.existsSync(path.join(reports, 'v1', 'writers'))) {
				const { writeStatusFixture } = await import(pathToFileURL(path.join(root, 'scripts', 'status-fixture.mjs')).href);
				writeStatusFixture(reports, { ccsDir: path.join(home, '.ccs'), withKinds: true });
				// The writer folder also holds the card assets status-view.json's stubbed deck names
				// (cards/F-Q3.assets/…): a page route answers them while a test runs, but a card video the
				// page is still fetching once the next test's beforeEach has unrouted every route asks the
				// real server, which had no such file and answered 404 — the console error failed the check
				// that followed (TOOL-ISSUES 61). The server now serves what the deck asks for, ranges included.
				const assets = path.join(reports, 'v1', 'writers', 'vm.pm-fo-lead', 'cards', 'F-Q3.assets');
				fs.mkdirSync(assets, { recursive: true });
				for (const name of ['option-a.jpg', 'option-b.mp4', 'option-b-poster.jpg'])
					fs.copyFileSync(path.join(root, 'web-dashboard', 'leptos', 'fixtures', 'media', name), path.join(assets, name));
				// The Model Scoreboard reads runs and the catalog from the same folder.
				const { writeScoreboardFixture } = await import(pathToFileURL(path.join(root, 'scripts', 'scoreboard-fixture.mjs')).href);
				writeScoreboardFixture(reports);
			}
			// The rail test opens a pinned thread's sheet. Pins live in T3's state database under HOME, so the kit seeds
			// one there and one fixture report that names it (kit-pins.mjs); a pin with no report is silent and draws no
			// row. Skip it for `--set reports=` (that flow copies real reports for comparisons) and for realPins.
			if (!ctx.args.reports && !ctx.args.realPins) {
				const { seedKitPin } = await import('./kit-pins.mjs');
				await seedKitPin({ home, reports });
			}
			// The kit's own Rust service (rust-home-builder.mjs): Home's view from the data checks stub in the page
			// (`--set rustHome=1`), and Analytics' served view from the answer a check stubs (always, so the page can
			// be drawn from made-up data the server under test never sees). It needs a built aac-http.
			if (fs.existsSync(rustBinary)) builder = await startRustBuilder(rustBinary, root);
			return { home, reports, port: +ctx.args.port || (await ctx.freePort()) };
		},
		// CCS_HOME alone is not enough: some provider collectors read the real home (CLI logins, usage files, ssh keys
		// for other machines). Every home-like variable points at the temporary folder, so no real account shows up.
		server: (_, s) => ({
			command: [...(cut ? [cli] : [process.execPath, cli]), 'dashboard', '--no-open', '--host', '127.0.0.1', '--port', String(s.port)], cwd: root, url: `http://127.0.0.1:${s.port}/`, timeoutMs: +ctx.args.serverTimeout || 240000, // node_modules on the share can take 90 s to load
			env: { CCS_HOME: s.home, HOME: s.home, USERPROFILE: s.home, APPDATA: path.join(s.home, 'AppData', 'Roaming'), LOCALAPPDATA: path.join(s.home, 'AppData', 'Local'), XDG_CONFIG_HOME: path.join(s.home, '.config'), XDG_DATA_HOME: path.join(s.home, '.local', 'share'), XDG_STATE_HOME: path.join(s.home, '.local', 'state'), XDG_CACHE_HOME: path.join(s.home, '.cache'), CODEX_HOME: path.join(s.home, '.codex'), CLAUDE_CONFIG_DIR: path.join(s.home, '.claude'), AAC_AGENT_REPORTS_DIR: s.reports, AAC_PM_MAIL_REGISTRY_DIR: path.join(s.reports, 'pm-mail-registry'), AAC_STATUS_DOORBELL: 'off',
				AAC_CURSOR_BILLING_ENABLED: '0', AAC_CURSOR_API_BASE: 'http://127.0.0.1:1',
				// `--set realPins=1`: this machine's real T3 pins, opened read-only by the status module (the other machines'
				// pins come over ssh, set up above).
				...(ctx.args.realPins ? { AAC_T3_STATE_DB: path.join(os.homedir(), '.t3', 'userdata', 'statev2.sqlite') } : {}),
				...(cut ? {
					CCS_DIR: path.join(s.home, '.ccs'), AAC_AGENT_VERBS: 'off', AAC_AGENT_TRANSPORT: 'off',
					AAC_STORE_SHARE_BACKUP_DIR: 'off', SSH_AUTH_SOCK: '',
					...(rustOwned ? {
						AAC_RUST_CUT_NATIVE_ROUTES: 'off',
						AAC_RUST_GROUP_COLLECTION: 'off', AAC_RUST_GROUP_RENEWAL: 'off'
					} : {}),
					// `--set homeView=off`: the switch-off boot. The native launcher offers Home by default
					// (crates/aac-http/src/public_auth/native_owners.rs), so a run that wants the off case asks for it.
					...(ctx.args.homeView === 'off' ? { AAC_RUST_HOME_VIEW: 'off', AAC_RUST_GROUP_HOME: 'off' } : {})
				} : { ...(rustHome
					? { AAC_RUST_SERVICE: 'on', AAC_RUST_HOME_VIEW: 'on', AAC_RUST_SERVICE_BINARY: rustBinary, AAC_RUST_GROUP_HOME: rustHomeFed ? 'on' : 'off' }
					: { AAC_RUST_SERVICE: 'off', AAC_RUST_HOME_VIEW: 'off', AAC_RUST_GROUP_HOME: 'off' }),
				AAC_RUST_STORE: cut ? 'on' : 'off' }) }
		}),
		async teardown(_, s) {
			if (builder) {
				// what the kit's Rust service did with the stubbed Home data, for the run's report
				fs.writeFileSync(path.join(ctx.dir, 'rust-home.json'), `${JSON.stringify(builder.stats, null, 1)}\n`);
				builder.stop();
				builder = null;
			}
			if (!s || !s.home) return;
			// The realPins link to ~/.ssh goes first, by itself, so removing the home can never reach the real folder.
			const ssh = path.join(s.home, '.ssh');
			if (fs.lstatSync(ssh, { throwIfNoEntry: false })?.isSymbolicLink()) fs.unlinkSync(ssh);
			if (!ctx.args.keep) fs.rmSync(s.home, { recursive: true, force: true });
		},
		viewport: { width: 1920, height: 1080 },
		// Signed out on an empty CCS_HOME, the update status call answers 401 by design
		consoleErrors: { fail: true, allow: [/status of 401 .*\/api\/app-updates\/status/] },
		// A failed request fails the check, except these known-benign ones:
		// - a video with preload="metadata" stops its own request once it has the metadata (net::ERR_ABORTED).
		failedRequests: { fail: true, allow: [/\/api\/status\/files\/.*\.(mp4|webm)\b/] },
		// Each test starts with no API stubs: accounts-clicks' synthetic accounts must not reach smoke's empty Home, even after a test that threw
		async beforeEach(t) { await t.page.unrouteAll({ behavior: 'ignoreErrors' }); homeStubs.delete(t.page); },
		helpers: {
			// A test that provokes failed requests on purpose (a stubbed 500, a refused read, a sign-out that aborts reads
			// in flight) names them here, matched by URL, with why. Every other failed request in the test still fails
			// its end-of-test requests check (failedRequests.fail above).
			async provokedRequests(t, allow, why) {
				return t.noFailedRequests(`requests the test provokes: ${why}`, { allow });
			},
			// Sign in for real: on an unconfigured home, loopback setup turns dashboard sign-in on and starts a session
			// (POST /api/auth/setup); afterwards the same credentials sign in. Cookies land in this page's context.
			async signIn(t, { username = 'labadmin', password = 'Lab-Correct-Horse-Battery-9' } = {}) {
				// fetch from the page itself: the cookie must land in the page's own jar (page.request doesn't share it
				// with the default context of a CDP-attached browser)
				if (!t.page.url().startsWith(t.run.baseURL)) await t.goto('/api/health', { settleMs: 0 });
				const r = await t.page.evaluate(async (cred) => {
					const check = await (await fetch('/api/auth/check', { credentials: 'same-origin' })).json();
					if (check.authenticated) return { ok: true, status: 200, body: 'already signed in' };
					const setup = await (await fetch('/api/auth/setup', { credentials: 'same-origin' })).json();
					const res = await fetch(setup.configured ? '/api/auth/login' : '/api/auth/setup', { method: 'POST', credentials: 'same-origin', headers: { 'content-type': 'application/json' }, body: JSON.stringify(cred) });
					return { ok: res.ok, status: res.status, body: (await res.text()).slice(0, 200) };
				}, { username, password });
				return t.check('signed in', r.ok, `setup/login answered ${r.status}: ${r.body}`, { hard: true });
			},
			// Open a tab of the app frame (home, analytics, accounts, status, scoreboard) with ?e2e; ready when the frame is
			// drawn signed in (its shell) and the loading splash over it has gone (ui/splash.rs), or, with signIn: false,
			// when the sign-in page is.
			async open(t, { page = 'home', signIn = true, query = '' } = {}) {
				if (signIn) await t.app.signIn();
				await t.goto(`/app/${page}?e2e${query ? '&' + query : ''}`, { settleMs: 300 });
				if (signIn) await t.until(`${page} ready (signed in)`, () => !!document.querySelector('.shell') && !document.querySelector('.signin-page') && !document.querySelector('.boot-splash'), null, { timeout: 60000, hard: true });
				else await t.until(`${page} ready (sign-in page)`, () => !!document.querySelector('.signin-page input[name="username"]'), null, { timeout: 60000, hard: true });
				return true;
			},
			// Synthetic API answers (shape them like src/web-server/services/*-types.ts; made-up names only). The
			// fixture servers answer the served view by default (`--set rustHome=0` leaves the route to the server
			// under test): Home's three answers also feed GET /api/views/home and GET /api/views/details — the
			// dashboard offers the server view (and the page is told it was offered before, so its first read asks),
			// and the kit's Rust service builds those views from the stubbed data through its own fed generations
			// (startRustBuilder above).
			async stub(t, apiPath, json) {
				if (!rustHome || !builder || !HOME_INPUTS.has(apiPath)) {
					await t.page.route((u) => new URL(u).pathname === apiPath, (r) => r.fulfill({ json }));
					return;
				}
				let stubs = homeStubs.get(t.page);
				if (!stubs) {
					stubs = new Map();
					homeStubs.set(t.page, stubs);
					await t.page.addInitScript(() => { try { localStorage.setItem('aac.homeServerView', '1'); } catch {} });
					// The page's own request headers, cookie included, to the real route for anything not stubbed.
					const read = async (route, p) => {
						if (stubs.has(p)) return stubs.get(p);
						const answer = await route.fetch({ url: new URL(p, new URL(route.request().url())).href });
						return answer.ok() ? answer.json() : null;
					};
					await t.page.route((u) => new URL(u).pathname === '/api/views/home', async (route) => {
						const request = route.request();
						const url = new URL(request.url());
						const json = await builder.reply({
							dashboard: await read(route, '/api/accounts/dashboard'),
							profiles: (await read(route, '/api/claude/desktop-profiles'))?.profiles ?? null,
							antigravity: await read(route, '/api/antigravity/profiles'),
							contextHeader: request.headers()['x-aac-home-context'],
							platform: url.searchParams.get('platform') ?? 'mac',
						});
						await route.fulfill({ json });
					});
					// Details, from the same stubbed answers: the page asks for the account it opened in the data it drew.
					await t.page.route((u) => new URL(u).pathname === '/api/views/details', async (route) => {
						const request = route.request();
						const url = new URL(request.url());
						const view = await builder.details({
							id: url.searchParams.get('id') ?? '',
							dashboard: await read(route, '/api/accounts/dashboard'),
							profiles: (await read(route, '/api/claude/desktop-profiles'))?.profiles ?? null,
							antigravity: await read(route, '/api/antigravity/profiles'),
							contextHeader: request.headers()['x-aac-home-context'],
							platform: url.searchParams.get('platform') ?? 'mac',
						});
						await route.fulfill(view ? { json: view } : { status: 404, json: { error: 'No account view is available.' } });
					});
				}
				const offered = apiPath === '/api/accounts/dashboard' ? builder.offered(json) : json;
				stubs.set(apiPath, offered);
				await t.page.route((u) => new URL(u).pathname === apiPath, (r) => r.fulfill({ json: offered }));
			},
			/** `--set rustHome=1`: what the kit's Rust service built and refused so far (null with the switch off). */
			rustHome() { return builder ? structuredClone(builder.stats) : null; },
			/** The served Home view for a made-up dashboard and profiles (the front door's legacy shape with
			 *  `view: null` when the service refuses it; `null` with no builder). */
			homeView(_t, { dashboard, profiles = null, antigravity = null, contextHeader = '', platform = 'mac' }) {
				return builder ? builder.reply({ dashboard, profiles, antigravity, contextHeader, platform }) : Promise.resolve(null);
			},
			/** Compose Details for the requested account from the fixture's held dashboard answers. */
			detailsView(_t, input) {
				return builder ? builder.details(input) : Promise.resolve(null);
			},
			/** The served Analytics view for a made-up answer and the page's context header (null: refused). */
			rustAnalytics(_t, payload, context) { return builder ? builder.analytics(payload, context) : Promise.resolve(null); },
			/** What the kit's Rust service served for Analytics so far (null: no builder). */
			rustAnalyticsStats() { return builder ? structuredClone(builder.stats) : null; },
			// Details reads each account's reset inventory (GET /api/accounts/<id>/reset-claims). A server without the
			// native reset backend (the VM) answers 503; this answers as a backend with nothing to report ('unavailable'),
			// so Details draws the dashboard's own reset rows, as on that 503, without a console error. For checks of
			// synthetic accounts whose subject isn't resets.
			async noResets(t) {
				const answer = { status: 'unavailable', reason: 'Fixture: no reset backend.', grants: [], history: [] };
				await t.page.route((u) => /^\/api\/accounts\/[^/]+\/reset-claims$/.test(new URL(u).pathname), (r) =>
					r.request().method() === 'GET' ? r.fulfill({ json: answer }) : r.continue());
			}
		}
	};
};
