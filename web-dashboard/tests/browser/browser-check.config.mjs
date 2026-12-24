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
	const rustHome = ctx.args.rustHome !== '0';
	const cut = true;
	const cli = path.join(root, 'dist', 'native', process.platform === 'win32' ? 'ai-account-center.exe' : 'ai-account-center');
	if (!fs.existsSync(cli) || !fs.existsSync(path.join(root, 'dist', 'ui', 'app', 'index.html'))) {
		throw new Error(`no built native dashboard in ${root}/dist: run bun run build on a Rust build host (Nas1 or the 1070ti; never the VM), or copy a built dist/ (see web-dashboard/tests/browser/README.md)`);
	}
	if (ctx.fleet) throw new Error('--host: the dashboard listens on 127.0.0.1 and setup is loopback-only, so a browser on another machine can\'t use it. Run from a checkout on that machine.');
	const rustBinary = path.resolve(String(ctx.args.rustBinary || process.env.RUST_SERVICE_BINARY || path.join(root, 'dist', 'native', 'aac-http')));
	if (rustHome && !fs.existsSync(rustBinary)) throw new Error(`rustHome: no aac-http binary at ${rustBinary} (set RUST_SERVICE_BINARY, or build it on a build host: cargo build --release --locked -p aac-http; --set rustHome=0 leaves GET /api/views/home to the server under test)`);
	let builder = null;
	let builderStatsAtTest = null;
	let builderStatsWall = 0;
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
			const reports = path.join(home, 'agent-reports');
			if (ctx.args.reports) {
				fs.cpSync(path.resolve(String(ctx.args.reports)), reports, { recursive: true });
				if (ctx.args.registry) fs.cpSync(path.resolve(String(ctx.args.registry)), path.join(reports, 'pm-mail-registry'), { recursive: true });
			}
			if (ctx.args.realPins && !fs.existsSync(path.join(home, '.ssh'))) fs.symlinkSync(path.join(os.homedir(), '.ssh'), path.join(home, '.ssh'));
			if (!fs.existsSync(path.join(reports, 'v1', 'writers'))) {
				const { writeStatusFixture } = await import(pathToFileURL(path.join(root, 'scripts', 'status-fixture.mjs')).href);
				writeStatusFixture(reports, { ccsDir: path.join(home, '.ccs'), withKinds: true });
				const assets = path.join(reports, 'v1', 'writers', 'vm.pm-fo-lead', 'cards', 'F-Q3.assets');
				fs.mkdirSync(assets, { recursive: true });
				for (const name of ['option-a.jpg', 'option-b.mp4', 'option-b-poster.jpg'])
					fs.copyFileSync(path.join(root, 'web-dashboard', 'leptos', 'fixtures', 'media', name), path.join(assets, name));
				const { writeScoreboardFixture } = await import(pathToFileURL(path.join(root, 'scripts', 'scoreboard-fixture.mjs')).href);
				writeScoreboardFixture(reports);
			}
			if (!ctx.args.reports && !ctx.args.realPins) {
				const { seedKitPin } = await import('./kit-pins.mjs');
				await seedKitPin({ home, reports });
			}
			if (fs.existsSync(rustBinary)) builder = await startRustBuilder(rustBinary, root);
			return { home, reports, port: +ctx.args.port || (await ctx.freePort()) };
		},
		server: (_, s) => ({
			command: [...(cut ? [cli] : [process.execPath, cli]), 'dashboard', '--no-open', '--host', '127.0.0.1', '--port', String(s.port)], cwd: root, url: `http://127.0.0.1:${s.port}/`, timeoutMs: +ctx.args.serverTimeout || 240000,
			env: { CCS_HOME: s.home, HOME: s.home, USERPROFILE: s.home, APPDATA: path.join(s.home, 'AppData', 'Roaming'), LOCALAPPDATA: path.join(s.home, 'AppData', 'Local'), XDG_CONFIG_HOME: path.join(s.home, '.config'), XDG_DATA_HOME: path.join(s.home, '.local', 'share'), XDG_STATE_HOME: path.join(s.home, '.local', 'state'), XDG_CACHE_HOME: path.join(s.home, '.cache'), CODEX_HOME: path.join(s.home, '.codex'), CLAUDE_CONFIG_DIR: path.join(s.home, '.claude'), AAC_AGENT_REPORTS_DIR: s.reports, AAC_PM_MAIL_REGISTRY_DIR: path.join(s.reports, 'pm-mail-registry'), AAC_STATUS_DOORBELL: 'off',
				AAC_CURSOR_BILLING_ENABLED: '0', AAC_CURSOR_API_BASE: 'http://127.0.0.1:1',
				...(ctx.args.realPins ? { AAC_T3_STATE_DB: path.join(os.homedir(), '.t3', 'userdata', 'statev2.sqlite') } : {}),
				...(cut ? {
					CCS_DIR: path.join(s.home, '.ccs'), AAC_AGENT_VERBS: 'off', AAC_AGENT_TRANSPORT: 'off',
					AAC_STORE_SHARE_BACKUP_DIR: 'off', SSH_AUTH_SOCK: '',
					...(rustOwned ? {
						AAC_RUST_CUT_NATIVE_ROUTES: 'off',
						AAC_RUST_GROUP_COLLECTION: 'off', AAC_RUST_GROUP_RENEWAL: 'off'
					} : {}),
					...(ctx.args.homeView === 'off' ? { AAC_RUST_HOME_VIEW: 'off', AAC_RUST_GROUP_HOME: 'off' } : {})
				} : { ...(rustHome
					? { AAC_RUST_SERVICE: 'on', AAC_RUST_HOME_VIEW: 'on', AAC_RUST_SERVICE_BINARY: rustBinary, AAC_RUST_GROUP_HOME: rustHomeFed ? 'on' : 'off' }
					: { AAC_RUST_SERVICE: 'off', AAC_RUST_HOME_VIEW: 'off', AAC_RUST_GROUP_HOME: 'off' }),
				AAC_RUST_STORE: cut ? 'on' : 'off' }) }
		}),
		async teardown(_, s) {
			if (builder) {
				fs.writeFileSync(path.join(ctx.dir, 'rust-home.json'), `${JSON.stringify(builder.stats, null, 1)}\n`);
				builder.stop();
				builder = null;
			}
			if (!s || !s.home) return;
			const ssh = path.join(s.home, '.ssh');
			if (fs.lstatSync(ssh, { throwIfNoEntry: false })?.isSymbolicLink()) fs.unlinkSync(ssh);
			if (!ctx.args.keep) fs.rmSync(s.home, { recursive: true, force: true });
		},
		viewport: { width: 1920, height: 1080 },
		consoleErrors: { fail: true, allow: [/status of 401 .*\/api\/app-updates\/status/] },
		failedRequests: { fail: true, allow: [/\/api\/status\/files\/.*\.(mp4|webm)\b/] },
		async beforeEach(t) { builderStatsAtTest = builder ? { ...builder.stats } : null; builderStatsWall = Date.now(); await t.page.unrouteAll({ behavior: 'ignoreErrors' }); homeStubs.delete(t.page); },
		helpers: {
			async provokedRequests(t, allow, why) {
				return t.noFailedRequests(`requests the test provokes: ${why}`, { allow });
			},
			async signIn(t, { username = 'labadmin', password = 'Lab-Correct-Horse-Battery-9' } = {}) {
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
			async open(t, { page = 'home', signIn = true, query = '' } = {}) {
				if (signIn) await t.app.signIn();
				await t.goto(`/app/${page}?e2e${query ? '&' + query : ''}`, { settleMs: 300 });
				if (signIn) await t.until(`${page} ready (signed in)`, () => !!document.querySelector('.shell') && !document.querySelector('.signin-page') && !document.querySelector('.boot-splash'), null, { timeout: 60000, hard: true });
				else await t.until(`${page} ready (sign-in page)`, () => !!document.querySelector('.signin-page input[name="username"]'), null, { timeout: 60000, hard: true });
				return true;
			},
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
				let disposed = false;
				const page = t.page;
				const gone = () => disposed || page.isClosed();
				const letGo = (err) => {
					disposed ||= /has been (?:disposed|closed)/.test(String(err?.message));
					return gone();
				};
				const read = async (route, p) => {
					if (stubs.has(p)) return stubs.get(p);
					try {
						const answer = await route.fetch({ url: new URL(p, new URL(route.request().url())).href });
						return answer.ok() ? await answer.json() : null;
					} catch (err) {
						if (letGo(err)) return null;
						throw err;
					}
				};
				const serve = async (route, answer) => {
					if (gone()) return;
					try {
						await route.fulfill(answer);
					} catch (err) {
						if (!letGo(err)) throw err;
					}
				};
				await t.page.route((u) => new URL(u).pathname === '/api/views/home', async (route) => {
					const request = route.request();
					const url = new URL(request.url());
					const input = {
						dashboard: await read(route, '/api/accounts/dashboard'),
						profiles: (await read(route, '/api/claude/desktop-profiles'))?.profiles ?? null,
						antigravity: await read(route, '/api/antigravity/profiles'),
						contextHeader: request.headers()['x-aac-home-context'],
						platform: url.searchParams.get('platform') ?? 'mac',
					};
					if (gone()) return;
					await serve(route, { json: await builder.reply(input) });
				});
				await t.page.route((u) => new URL(u).pathname === '/api/views/details', async (route) => {
					const request = route.request();
					const url = new URL(request.url());
					const input = {
						id: url.searchParams.get('id') ?? '',
						dashboard: await read(route, '/api/accounts/dashboard'),
						profiles: (await read(route, '/api/claude/desktop-profiles'))?.profiles ?? null,
						antigravity: await read(route, '/api/antigravity/profiles'),
						contextHeader: request.headers()['x-aac-home-context'],
						platform: url.searchParams.get('platform') ?? 'mac',
					};
					if (gone()) return;
					const view = await builder.details(input);
					await serve(route, view ? { json: view } : { status: 404, json: { error: 'No account view is available.', reason: builder.stats.detailsDecline } });
				});
				}
				const offered = apiPath === '/api/accounts/dashboard' ? builder.offered(json) : json;
				stubs.set(apiPath, offered);
				await t.page.route((u) => new URL(u).pathname === apiPath, (r) => r.fulfill({ json: offered }));
			},
			rustHome() {
				if (!builder) return null;
				const seen = structuredClone(builder.stats);
				if (builderStatsAtTest) for (const key of Object.keys(seen)) if (typeof seen[key] === 'number') seen[key] -= builderStatsAtTest[key] ?? 0;
				if (seen.lastRefusal && seen.lastRefusal.wall < builderStatsWall) {
					seen.lastRefusal = null;
					seen.lastDecline = '';
				}
				return seen;
			},
			homeView(_t, { dashboard, profiles = null, antigravity = null, contextHeader = '', platform = 'mac' }) {
				return builder ? builder.reply({ dashboard, profiles, antigravity, contextHeader, platform }) : Promise.resolve(null);
			},
			detailsView(_t, input) {
				return builder ? builder.details(input) : Promise.resolve(null);
			},
			rustAnalytics(_t, payload, context, scene) { return builder ? builder.analytics(payload, context, scene) : Promise.resolve(null); },
			rustAnalyticsStats() { return builder ? structuredClone(builder.stats) : null; },
			async noResets(t) {
				const answer = { status: 'unavailable', reason: 'Fixture: no reset backend.', grants: [], history: [] };
				await t.page.route((u) => /^\/api\/accounts\/[^/]+\/reset-claims$/.test(new URL(u).pathname), (r) =>
					r.request().method() === 'GET' ? r.fulfill({ json: answer }) : r.continue());
			}
		}
	};
};
