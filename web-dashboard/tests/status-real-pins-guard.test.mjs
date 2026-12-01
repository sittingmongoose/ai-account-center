// TOOL-ISSUES status-regression-R1-L1 (2026-11-13-status-regression/REVIEW-1.md L1):
// `--set realPins=1` captures full thread/sheet text and screenshots into `t.run.dir`.
// Both browser-check setup and status-real-pins.check.mjs must refuse any output
// directory that resolves inside a Git checkout (including worktrees and symlinks)
// before touching the browser or creating a temporary home.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import browserCheckConfig from './browser/browser-check.config.mjs';
import { tests as realPinsTests } from './browser/checks/status-real-pins.check.mjs';

const CHECK_NAME = 'status real pins: every row and sheet';
const CONFIG_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), 'browser');

function withTempRoot(fn) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-real-pins-guard-'));
  return Promise.resolve()
    .then(() => fn(root))
    .finally(() => {
      fs.rmSync(root, { recursive: true, force: true });
    });
}

function fakeHarness(runDir, args = { realPins: '1' }) {
  let browserTouched = false;
  let checks = 0;
  const touch = (what) => async () => {
    browserTouched = true;
    throw new Error(`browser action (${what}) ran before output guard`);
  };
  return {
    get browserTouched() {
      return browserTouched;
    },
    get checks() {
      return checks;
    },
    t: {
      args,
      run: { dir: runDir },
      viewport: touch('viewport'),
      newContext: touch('newContext'),
      goto: touch('goto'),
      until: touch('until'),
      shot: touch('shot'),
      crop: touch('crop'),
      app: { signIn: touch('signIn') },
      async check() {
        checks += 1;
      },
    },
  };
}

function makeFakeRepo(dir, { worktree = false } = {}) {
  fs.mkdirSync(dir, { recursive: true });
  if (worktree) {
    fs.writeFileSync(path.join(dir, '.git'), 'gitdir: /nonexistent/worktree\n');
  } else {
    fs.mkdirSync(path.join(dir, '.git'), { recursive: true });
  }
}

test('status-real-pins refuses an output directory inside a Git checkout (.git dir)', async () => {
  await withTempRoot(async (root) => {
    const repo = path.join(root, 'repo');
    const out = path.join(repo, 'captures');
    makeFakeRepo(repo);
    fs.mkdirSync(out, { recursive: true });

    const harness = fakeHarness(out);
    await assert.rejects(() => realPinsTests[CHECK_NAME](harness.t), /Git checkout/i);
    assert.equal(harness.browserTouched, false, 'guard must refuse before driving the browser');
    assert.deepEqual(fs.readdirSync(out), [], 'no private capture file may be written');
  });
});

test('status-real-pins refuses an output directory inside a Git worktree (.git file)', async () => {
  await withTempRoot(async (root) => {
    const worktree = path.join(root, 'wt');
    const out = path.join(worktree, 'nested', 'out');
    makeFakeRepo(worktree, { worktree: true });
    fs.mkdirSync(out, { recursive: true });

    const harness = fakeHarness(out);
    await assert.rejects(() => realPinsTests[CHECK_NAME](harness.t), /Git checkout/i);
    assert.equal(harness.browserTouched, false);
  });
});

test('status-real-pins refuses a symlink whose target resolves inside a Git checkout', async () => {
  await withTempRoot(async (root) => {
    const repo = path.join(root, 'repo');
    const target = path.join(repo, 'inside');
    const link = path.join(root, 'outside-link');
    makeFakeRepo(repo);
    fs.mkdirSync(target, { recursive: true });
    fs.symlinkSync(target, link);

    const harness = fakeHarness(link);
    await assert.rejects(() => realPinsTests[CHECK_NAME](harness.t), /Git checkout/i);
    assert.equal(harness.browserTouched, false);
  });
});

test('status-real-pins refuses a not-yet-created nested output path inside a Git checkout', async () => {
  await withTempRoot(async (root) => {
    const repo = path.join(root, 'repo');
    const out = path.join(repo, 'not', 'created', 'yet');
    makeFakeRepo(repo);

    const harness = fakeHarness(out);
    await assert.rejects(() => realPinsTests[CHECK_NAME](harness.t), /Git checkout/i);
    assert.equal(harness.browserTouched, false);
  });
});

test('status-real-pins without realPins flag stays a quiet no-op even if run dir is in a checkout', async () => {
  await withTempRoot(async (root) => {
    const repo = path.join(root, 'repo');
    const out = path.join(repo, 'out');
    makeFakeRepo(repo);
    fs.mkdirSync(out, { recursive: true });

    const harness = fakeHarness(out, {});
    await realPinsTests[CHECK_NAME](harness.t);
    assert.equal(harness.browserTouched, false);
    assert.equal(harness.checks, 0);
  });
});

test('browser-check setup refuses realPins=1 when ctx.dir resolves inside a Git checkout', async () => {
  await withTempRoot(async (root) => {
    const repo = path.join(root, 'fake-repo');
    const out = path.join(repo, 'run-out');
    makeFakeRepo(repo);
    fs.mkdirSync(path.join(repo, 'dist', 'native'), { recursive: true });
    fs.mkdirSync(path.join(repo, 'dist', 'ui', 'app'), { recursive: true });
    fs.writeFileSync(
      path.join(repo, 'dist', 'native', process.platform === 'win32' ? 'ai-account-center.exe' : 'ai-account-center'),
      ''
    );
    fs.writeFileSync(path.join(repo, 'dist', 'ui', 'app', 'index.html'), '<!doctype html>');
    fs.mkdirSync(out, { recursive: true });

    const config = browserCheckConfig({
      configDir: CONFIG_DIR,
      dir: out,
      args: { repo, realPins: '1', rustHome: '0' },
      freePort: async () => 19999,
    });
    try {
      await assert.rejects(() => config.setup(), /Git checkout/i);
      assert.equal(
        fs.existsSync(path.join(out, 'home')),
        false,
        'setup must refuse before creating a run home or symlinking ~/.ssh'
      );
    } finally {
      const sshLink = path.join(out, 'home', '.ssh');
      if (fs.lstatSync(sshLink, { throwIfNoEntry: false })?.isSymbolicLink()) fs.unlinkSync(sshLink);
    }
  });
});

test('status-real-pins proceeds past the destination guard for a directory outside any Git checkout', async () => {
  await withTempRoot(async (root) => {
    const out = path.join(root, 'safe-out');
    fs.mkdirSync(out, { recursive: true });

    const harness = fakeHarness(out);
    await assert.rejects(
      () => realPinsTests[CHECK_NAME](harness.t),
      /browser action \(viewport\) ran before output guard/
    );
    assert.equal(harness.browserTouched, true);
  });
});
