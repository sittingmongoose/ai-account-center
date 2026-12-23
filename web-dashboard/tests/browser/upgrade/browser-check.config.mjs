import fs from 'node:fs';
import path from 'node:path';
import { createHash } from 'node:crypto';
import {
  allowRecordedRequestFailures,
  checkRecordedRequestFailures,
  recordRequestFailures,
} from '../request-failures.mjs';
import { configureHistoricalTests } from './consistent.check.mjs';
import { configureLiveTests } from './upgrade.check.mjs';
import { harnessRequest } from './harness-request.mjs';

const OFFLINE_READS = new Set(['/api/auth/setup', '/api/auth/check']);

export default (ctx) => {
  const repo = ctx.args.repo ? path.resolve(ctx.args.repo) : path.resolve(ctx.configDir, '..', '..', '..', '..');
  const ext = process.platform === 'win32' ? '.exe' : '';
  const cli = path.join(repo, 'dist', 'native', `ai-account-center${ext}`);
  const httpBin = path.join(repo, 'dist', 'native', `aac-http${ext}`);
  const uiDir = ctx.args.uiDir ? path.resolve(String(ctx.args.uiDir)) : path.join(repo, 'dist', 'ui');
  if (!fs.existsSync(cli) || !fs.existsSync(httpBin) || !fs.existsSync(path.join(uiDir, 'app', 'index.html'))) {
    throw new Error(
      `no built native dashboard in ${repo}/dist: run bun run build on a Rust build host (Nas1 or the 1070ti; never the VM), or copy a built dist/ (see web-dashboard/tests/browser/README.md)`
    );
  }
  if (ctx.fleet) {
    throw new Error(
      "--host: the native upgrade server listens on 127.0.0.1 and loopback setup is local-only, so a browser on another machine can't use it. Run from a checkout on that machine."
    );
  }
  const liveSetting = ctx.args.liveUi ? String(ctx.args.liveUi) : '';
  const inlineAt = liveSetting.lastIndexOf('@');
  const inlineCommit = inlineAt > 0 ? liveSetting.slice(inlineAt + 1) : '';
  const inlineCommitValid = /^[0-9a-f]{7,40}$/i.test(inlineCommit);
  const liveUiDir = liveSetting ? path.resolve(inlineCommitValid ? liveSetting.slice(0, inlineAt) : liveSetting) : '';
  let liveCommit = inlineCommitValid ? inlineCommit : '';
  if (ctx.args.liveCommit) {
    const separate = String(ctx.args.liveCommit).trim();
    if (!/^[0-9a-f]{7,40}$/i.test(separate)) {
      throw new Error(`liveUi: --set liveCommit=${separate} is not a 7-40 character hex commit`);
    }
    if (liveCommit && liveCommit.toLowerCase() !== separate.toLowerCase()) {
      throw new Error(`liveUi: the commit in liveUi (${liveCommit}) differs from --set liveCommit (${separate})`);
    }
    liveCommit = separate;
  }
  if (liveUiDir) {
    if (!liveCommit) {
      throw new Error('liveUi: name the release commit with the setting: --set liveUi=<packaged live release dist/ui>@<release commit>');
    }
    const manifestPath = path.join(liveUiDir, 'ui-build-manifest.json');
    if (!fs.existsSync(path.join(liveUiDir, 'app', 'index.html')) || !fs.existsSync(manifestPath)) {
      throw new Error(`liveUi: no packaged release UI at ${liveUiDir} (expected app/index.html and ui-build-manifest.json)`);
    }
    const manifest = JSON.parse(fs.readFileSync(manifestPath, 'utf8'));
    const releaseCommit = String(manifest.commit ?? '').toLowerCase();
    if (!/^[0-9a-f]{7,40}$/.test(releaseCommit)) {
      throw new Error(`liveUi: ${manifestPath} carries no release commit`);
    }
    const requestedCommit = liveCommit.toLowerCase();
    if (!(releaseCommit === requestedCommit || releaseCommit.startsWith(requestedCommit) || requestedCommit.startsWith(releaseCommit))) {
      throw new Error(`liveUi: ${manifestPath} is release ${releaseCommit}, not the requested commit ${requestedCommit}`);
    }
    const notice = `liveUi: release commit ${releaseCommit} (${liveUiDir})`;
    console.log(notice);
    ctx.log(notice);
    const wasmPath = manifest.wasm?.path ? path.join(liveUiDir, manifest.wasm.path) : '';
    if (!wasmPath || !fs.existsSync(wasmPath)) {
      throw new Error(`liveUi: ${manifestPath} names no packaged wasm at ${manifest.wasm?.path ?? '(missing)'}`);
    }
    const sha = createHash('sha256').update(fs.readFileSync(wasmPath)).digest('hex');
    if (sha !== manifest.wasm?.sha256) {
      throw new Error('liveUi: the wasm does not match the release UI manifest (not the packaged release pages)');
    }
  }
  configureHistoricalTests(ctx.args, (name, setting) => {
    const note = `SKIP consistent › ${name} (missing --set ${setting}=<retained packaged UI>)`;
    console.log(note);
    ctx.log(note);
  });
  configureLiveTests(ctx.args, (name) => {
    const note = `SKIP upgrade › ${name} (missing --set liveUi=<packaged live release dist/ui>@<release commit>)`;
    console.log(note);
    ctx.log(note);
  });
  return {
    name: 'aac-upgrade',
    async setup() {
      const tempDir = path.join(ctx.dir, 'upgrade-runtime');
      fs.mkdirSync(tempDir, { recursive: true });
      const port = +ctx.args.port || (await ctx.freePort());
      return { tempDir, port };
    },
    server: (_, s) => ({
      command: [process.execPath, path.join(ctx.configDir, 'native-server.mjs'), String(s.port), repo, s.tempDir],
      cwd: repo,
      url: `http://127.0.0.1:${s.port}/__upgrade/ready`,
      timeoutMs: +ctx.args.serverTimeout || 60000,
      env: {
        AAC_UPGRADE_UI_DIR: uiDir,
        AAC_UPGRADE_LIVE_UI: liveUiDir,
        AAC_UPGRADE_LIVE_COMMIT: liveCommit,
        AAC_UPGRADE_OLDER_UI: ctx.args.olderUi ? path.resolve(String(ctx.args.olderUi)) : '',
        AAC_UPGRADE_PREVIOUS_UI: ctx.args.previousUi ? path.resolve(String(ctx.args.previousUi)) : '',
        AAC_UPGRADE_FIX1_UI: ctx.args.fix1Ui ? path.resolve(String(ctx.args.fix1Ui)) : '',
      },
    }),
    async teardown(_, s) {
      if (s?.tempDir && !ctx.args.keep) fs.rmSync(s.tempDir, { recursive: true, force: true });
    },
    viewport: { width: 1280, height: 900 },
    isolate: true,
    testTimeoutMs: 120000,
    consoleErrors: { fail: true, allow: [/WebSocket.*(?:failed|handshake)/i, /ERR_INTERNET_DISCONNECTED/] },
    failedRequests: { fail: true },
    beforeEach: allowRecordedRequestFailures,
    helpers: {
      async signIn(t, { username = 'labadmin', password = 'Lab-Correct-Horse-Battery-9' } = {}) {
        const origin = new URL(t.run.baseURL).origin;
        if (!t.page.url().startsWith(origin)) await t.goto('/__upgrade/ready', { settleMs: 0 });
        const r = await t.page.evaluate(async (cred) => {
          const check = await (await fetch('/api/auth/check', { credentials: 'same-origin' })).json();
          if (check.authenticated) return { ok: true, status: 200, body: 'already signed in' };
          const setup = await (await fetch('/api/auth/setup', { credentials: 'same-origin' })).json();
          const res = await fetch(setup.configured ? '/api/auth/login' : '/api/auth/setup', {
            method: 'POST',
            credentials: 'same-origin',
            headers: { 'content-type': 'application/json' },
            body: JSON.stringify(cred),
          });
          return { ok: res.ok, status: res.status, body: (await res.text()).slice(0, 200) };
        }, { username, password });
        return t.check('signed in', r.ok, `setup/login answered ${r.status}: ${r.body}`, { hard: true });
      },
      async control(t, values) {
        const reply = await harnessRequest(t.run.baseURL, '/__upgrade/control', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify(values),
        });
        if (reply.status !== 200) throw new Error(`control answered ${reply.status}`);
        return JSON.parse(reply.bytes.toString('utf8'));
      },
      async leavePage(t, action, page = t.page) {
        const origin = new URL(t.run.baseURL).origin;
        return recordRequestFailures(t, action, (request, event) => {
          const url = new URL(request.url());
          const read = request.method() === 'GET' ||
            (request.method() === 'POST' && url.pathname === '/api/views/analytics');
          return event.error === 'net::ERR_ABORTED' && read &&
            url.origin === origin && url.pathname.startsWith('/api/');
        }, page);
      },
      async offline(t, action) {
        const origin = new URL(t.run.baseURL).origin;
        return recordRequestFailures(t, async () => {
          await t.context.setOffline(true);
          try {
            return await action();
          } finally {
            await t.context.setOffline(false);
          }
        }, (request, event) => {
          const url = new URL(request.url());
          return event.error === 'net::ERR_INTERNET_DISCONNECTED' && request.method() === 'GET' &&
            url.origin === origin && OFFLINE_READS.has(url.pathname);
        });
      },
      async cancelledReads(t, name = 'requests: only reads the test\'s transitions cancelled', { allow = [] } = {}) {
        return checkRecordedRequestFailures(t, name, allow);
      },
      async builds(t) {
        const reply = await harnessRequest(t.run.baseURL, '/__upgrade/control');
        if (reply.status !== 200) throw new Error(`control read answered ${reply.status}`);
        const data = JSON.parse(reply.bytes.toString('utf8'));
        return data.builds;
      },
    },
  };
};
