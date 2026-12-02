// D7: a Rust service (aac-http) of the test harness's own, for Home data that never reaches the server under test (the
// kit's stubs, the device fixture proxy). Two native paths, no TypeScript recorder:
// - `build(envelope)` sends the M3 presentation envelope to the shared read dispatch (the device proxy's spec cases
//   already hold their envelopes);
// - `reply`/`details` are the front door's own path: the three answers become the held Home generations through
//   `/internal/home-inputs`, the composed Claude profiles become the manifest this service reads, and the page's
//   context header plus the feed ids answer `GET /api/views/home` and `GET /api/views/details`. Nothing here needs
//   the retired `envelope.ts`. The service gets a private temporary root, a random boot secret on stdin and no TCP
//   port, as the server's own does. Made-up data only.
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';

/** The front door's reserved service identity (the only caller of the internal producer routes). */
const FRONT_DOOR = { kind: 'session', id: 'front-door', role: 'service' };
/** This harness's own admin session, for the view reads. */
const ADMIN = { kind: 'session', id: 'harness-home-builder', role: 'admin' };

/** The raw JSON context from a Playwright request, including retained GET builds. */
export function analyticsRequestContext(request) {
	if (request.method() === 'POST') return request.postData() ?? '';
	return decodeURIComponent(request.headers()['x-aac-analytics-context'] ?? '');
}

/** Starts `binary` (aac-http) on a private socket. */
export async function startRustBuilder(binary, _repo) {
	const root = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'aacr-')));
	const bootId = randomBytes(12).toString('hex');
	const secret = randomBytes(32).toString('hex');
	const run = path.join(root, 'run');
	const dir = path.join(run, `aac-http-${bootId}`);
	fs.mkdirSync(dir, { recursive: true, mode: 0o700 });
	for (const p of [root, run, dir]) fs.chmodSync(p, 0o700);
	const socketPath = path.join(dir, 'http.sock');
	const child = spawn(binary, [], { stdio: ['pipe', 'ignore', 'ignore'], windowsHide: true });
	child.stdin.write(`${JSON.stringify({ ccsDir: root, socketPath, secret, bootId })}\n`);
	for (let waited = 0; !fs.existsSync(socketPath); waited += 20) {
		if (child.exitCode !== null || waited > 5000) throw new Error('the harness\'s aac-http did not start');
		await new Promise((resolve) => setTimeout(resolve, 20));
	}
	const stats = { built: 0, refused: 0, noContext: 0, failed: 0, details: 0, views: 0, viewsRefused: 0, viewsFailed: 0 };
	/** One private-socket call; `{status: 0}` when the socket refused. */
	const call = (target, { method = 'GET', principal = ADMIN, headers = {}, body = null } = {}) =>
		new Promise((resolve) => {
			const request = http.request(
				{
					socketPath,
					path: target,
					method,
					headers: {
						'x-aac-boot-secret': secret,
						'x-aac-principal': JSON.stringify(principal),
						...(body ? { 'content-type': 'application/json', 'content-length': Buffer.byteLength(body) } : {}),
						...headers,
					},
				},
				(res) => {
					const chunks = [];
					res.on('data', (c) => chunks.push(c));
					res.on('end', () => {
						let json = null;
						try { json = JSON.parse(Buffer.concat(chunks).toString('utf8')); } catch {}
						resolve({ status: res.statusCode, json, headers: res.headers });
					});
				}
			);
			request.on('error', () => { stats.failed++; resolve({ status: 0, json: null }); });
			request.end(body ?? undefined);
		});
	/** The Rust view for this envelope, or null (the shared read fallback: Rust refused it). */
	const build = async (envelope) => {
		const answer = await call('/api/views/home', {
			principal: { kind: 'session', id: 'harness-home-builder', role: 'admin' },
			headers: { 'content-type': 'application/json' },
			body: JSON.stringify(envelope),
		});
		if (answer.status === 200 && answer.json && answer.json.version === 3) {
			stats.built++;
			return answer.json;
		}
		stats.refused++;
		return null;
	};
	/**
	 * The served Analytics view for a page's answer and context (the same body the public route composes from), or
	 * null when the composer refused it. The context is the raw JSON the page sent.
	 */
	const analytics = async (payload, context) => {
		const answer = await call('/api/views/analytics', {
			headers: { 'content-type': 'application/json' },
			body: JSON.stringify({ payload, context }),
		});
		if (answer.status === 200 && answer.json && answer.json.view && answer.json.view.version === 7) {
			stats.views++;
			return answer.json;
		}
		stats.viewsRefused++;
		stats.lastDecline = answer.headers?.['x-aac-decline'] || `status ${answer.status}`;
		return null;
	};
	/**
	 * The composed Claude profiles the page stubbed, as the manifest this service reads: `profiles()` refuses a row
	 * with neither launcher, so every row carries its `mac`; a false `canOpen` is a launcher without an ssh host.
	 */
	const manifest = (profiles) => ({
		version: 1,
		profiles: (Array.isArray(profiles) ? profiles : [])
			.filter((row) => row && typeof row.id === 'string' && row.id)
			.map((row) => {
				const out = { id: row.id, email: `${row.id.replace(/[^A-Za-z0-9._-]/g, '-')}@fixture.invalid` };
				out.mac = row.mac?.canOpen
					? { sshHost: 'mac', launcherName: 'Claude', launcherPath: '/Applications/Claude.app' }
					: { launcherName: 'Claude', launcherPath: '/Applications/Claude.app' };
				if (row.windows)
					out.windows = row.windows.canOpen
						? { sshHost: 'windows', launcherName: 'Claude', launcherPath: 'C:/Claude/Claude.exe' }
						: { launcherName: 'Claude', launcherPath: 'C:/Claude/Claude.exe' };
				return out;
			}),
	});
	/** The page's clock from its context header (the words the page will draw with), else now. */
	const contextNow = (header) => {
		try {
			const ctx = JSON.parse(decodeURIComponent(header ?? ''));
			return Number.isInteger(ctx.now) ? ctx.now : null;
		} catch {
			return null;
		}
	};
	/** The held generations for these answers, and the feed header that names them. */
	const fed = async ({ dashboard, profiles, antigravity, contextHeader, platform }) => {
		const now = contextNow(contextHeader) ?? Date.now();
		const updatedAt = typeof dashboard?.updatedAt === 'string' && dashboard.updatedAt ? dashboard.updatedAt : new Date(now).toISOString();
		fs.writeFileSync(path.join(root, 'claude-desktop-profiles.json'), JSON.stringify(manifest(profiles)), { mode: 0o600 });
		const opens = (Array.isArray(profiles) ? profiles : [])
			.filter((row) => row && typeof row.id === 'string' && row.openOperation && typeof row.openOperation === 'object')
			.map((row) => [row.id, row.openOperation]);
		const platformWord = platform === 'windows' ? 'windows' : 'mac';
		const produced = await call('/internal/home-inputs', {
			method: 'PUT',
			principal: FRONT_DOOR,
			body: JSON.stringify({ platform: platformWord, secure: false, dashboard, opens, antigravity: antigravity ?? null }),
		});
		if (produced.status !== 200 || !produced.json || typeof produced.json.dashboard !== 'string') return null;
		const feed = JSON.stringify({
			platform: platformWord,
			secure: false,
			now,
			updatedAt,
			dashboard: produced.json.dashboard,
			opens: produced.json.opens,
			antigravity: produced.json.antigravity,
		});
		return { feed, now };
	};
	/** The same answers, as the front door's own read would answer them (`{schemaVersion, dashboard, profiles, antigravity, view}`). */
	const fallback = (input) => ({
		schemaVersion: 1,
		dashboard: input.dashboard,
		profiles: Array.isArray(input.profiles) ? input.profiles : null,
		antigravity: input.antigravity,
		view: null,
	});
	return {
		stats,
		build,
		analytics,
		/** The dashboard answer offering the server view (`server.views`), as the switch-on server sends it. */
		offered(dashboard) {
			return dashboard && typeof dashboard === 'object' && Array.isArray(dashboard.accounts)
				? { ...dashboard, server: { version: '', commit: null, ...dashboard.server, views: ['home'] } }
				: dashboard;
		},
		/** GET /api/views/home's answer for these inputs, from the service's own fed generations. */
		async reply(input) {
			const made = await fed(input);
			if (!made) {
				stats.noContext++;
				return fallback(input);
			}
			const answer = await call('/api/views/home', {
				headers: { 'x-aac-feed': made.feed, 'x-aac-home-context': input.contextHeader ?? '' },
			});
			if (answer.status !== 200 || !answer.json) {
				stats.refused++;
				// What the service named (`x-aac-decline`), for a check's own failure message.
				stats.lastDecline = answer.headers?.['x-aac-decline'] || `status ${answer.status}`;
				return fallback(input);
			}
			stats.built++;
			stats.lastDecline = '';
			return answer.json;
		},
		/** GET /api/views/details' answer for one account, or null when the service declines. */
		async details({ id, ...input }) {
			const made = await fed(input);
			if (!made || typeof id !== 'string' || !id) {
				stats.noContext++;
				return null;
			}
			const answer = await call('/api/views/details', {
				headers: {
					'x-aac-feed': made.feed,
					'x-aac-home-context': input.contextHeader ?? '',
					'x-aac-details-id': id,
				},
			});
			if (answer.status !== 200 || !answer.json || answer.json.id !== id) {
				stats.refused++;
				return null;
			}
			stats.details++;
			return answer.json;
		},
		stop() {
			child.stdin.end();
			child.kill('SIGTERM');
			fs.rmSync(root, { recursive: true, force: true });
		},
	};
}
