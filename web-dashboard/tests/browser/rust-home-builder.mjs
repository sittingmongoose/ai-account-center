import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';

const FRONT_DOOR = { kind: 'session', id: 'front-door', role: 'service' };
const ADMIN = { kind: 'session', id: 'harness-home-builder', role: 'admin' };

export function analyticsRequestContext(request) {
	if (request.method() === 'POST') return request.postData() ?? '';
	return decodeURIComponent(request.headers()['x-aac-analytics-context'] ?? '');
}

export const analyticsSceneAsked = (headers) => headers['x-aac-analytics-scene'] === '1';

const SOCKET_PATH_LIMIT = 100;
const SOCKET_TAIL = path.join('aacr-XXXXXX', 'run', `aac-http-${'f'.repeat(24)}`, 'http.sock');
const SOCKET_ROOTS = [os.tmpdir(), '/tmp'];

const builderRoot = () => {
	const base = SOCKET_ROOTS.find((dir) => fs.existsSync(dir) && Buffer.byteLength(path.join(dir, SOCKET_TAIL)) <= SOCKET_PATH_LIMIT);
	return fs.realpathSync(fs.mkdtempSync(path.join(base ?? os.tmpdir(), 'aacr-')));
};

export async function startRustBuilder(binary, _repo) {
	const root = builderRoot();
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
	const stats = { built: 0, refused: 0, noContext: 0, failed: 0, details: 0, views: 0, viewsRefused: 0, viewsFailed: 0, detailsDecline: '' };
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
	const analytics = async (payload, context, scene = false) => {
		const answer = await call('/api/views/analytics', {
			headers: { 'content-type': 'application/json' },
			body: JSON.stringify({ payload, context, ...(scene && { scene }) }),
		});
		if (answer.status === 200 && answer.json && answer.json.view && answer.json.view.version === 7) {
			stats.views++;
			return answer.json;
		}
		stats.viewsRefused++;
		stats.lastDecline = answer.headers?.['x-aac-decline'] || `status ${answer.status}`;
		return null;
	};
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
	const profilesFile = path.join(root, 'claude-desktop-profiles.json');
	let profilesWritten = null;
	const writeProfiles = (text) => {
		if (text === profilesWritten) return;
		const next = `${profilesFile}.next`;
		fs.writeFileSync(next, text, { mode: 0o600 });
		fs.renameSync(next, profilesFile);
		profilesWritten = text;
	};
	const contextNow = (header) => {
		try {
			const ctx = JSON.parse(decodeURIComponent(header ?? ''));
			return Number.isInteger(ctx.now) ? ctx.now : null;
		} catch {
			return null;
		}
	};
	const fed = async ({ dashboard, profiles, antigravity, contextHeader, platform }) => {
		const now = contextNow(contextHeader) ?? Date.now();
		const updatedAt = typeof dashboard?.updatedAt === 'string' && dashboard.updatedAt ? dashboard.updatedAt : new Date(now).toISOString();
		writeProfiles(JSON.stringify(manifest(profiles)));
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
		offered(dashboard) {
			return dashboard && typeof dashboard === 'object' && Array.isArray(dashboard.accounts)
				? { ...dashboard, server: { version: '', commit: null, ...dashboard.server, views: ['home'] } }
				: dashboard;
		},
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
				stats.lastDecline = answer.headers?.['x-aac-decline'] || `status ${answer.status}`;
				return fallback(input);
			}
			stats.built++;
			stats.lastDecline = '';
			return answer.json;
		},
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
				stats.detailsDecline = answer.headers?.['x-aac-decline'] || `status ${answer.status}`;
				return null;
			}
			stats.details++;
			stats.detailsDecline = '';
			return answer.json;
		},
		stop() {
			child.stdin.end();
			child.kill('SIGTERM');
			fs.rmSync(root, { recursive: true, force: true });
		},
	};
}
