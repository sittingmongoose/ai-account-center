import { describe, expect, it, afterEach } from 'bun:test';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const helperPath = path.resolve(import.meta.dir, '../../shared/fixtures/test-environment.js');
const node = process.env.AAC_TEST_NODE_BINARY || 'node';
// The helper is CommonJS; load it through createRequire or import default.
// Bun handles CJS interop, so we use require-equivalent via import.
const helper = await import(helperPath);
const mod = helper.default ?? helper;

const trackSet = mod._tracked;
const getShared = mod._getSharedCacheRoot;
const sweep = mod._sweepStaleTestHomes;

async function runChildThatCreatesHome(signal?: NodeJS.Signals, env: NodeJS.ProcessEnv = process.env) {
  // Child creates a test home via the helper and prints its path, then waits if signal is requested.
  const script = `
    const m = require(${JSON.stringify(helperPath)});
    const home = m._createIsolatedTestHome();
    process.stdout.write(home + "\\n");
    process.stdout.write("READY\\n");
    // Keep alive until we receive signal or explicit exit
    ${signal ? 'setInterval(() => {}, 50);' : ''}
  `;
  if (!signal) {
    // Normal exit: use spawnSync so we reliably capture stdout even when the child exits immediately.
    const res = spawnSync(node, ['-e', script], {
      encoding: 'utf8',
      env,
      timeout: 5000,
    });
    if (res.error) throw res.error;
    const home = (res.stdout || '').trim().split('\n')[0];
    return home;
  }
  const child = Bun.spawn([node, '-e', script], {
    stdout: 'pipe',
    stderr: 'pipe',
    env,
  });
  const reader = child.stdout.getReader();
  const decoder = new TextDecoder();
  let output = '';
  try {
    while (!output.includes('\nREADY\n')) {
      const { value, done } = await reader.read();
      if (done) break;
      output += decoder.decode(value, { stream: true });
    }
    const [home, ready] = output.split('\n');
    if (ready !== 'READY' || !output.endsWith('\nREADY\n') ||
        !path.isAbsolute(home) || !fs.statSync(home, { throwIfNoEntry: false })?.isDirectory()) {
      throw new Error('Cleanup child did not report a ready test home');
    }
    child.kill(signal);
    await child.exited;
    return home;
  } finally {
    await reader.cancel();
    if (child.exitCode === null && child.signalCode === null) child.kill('SIGKILL');
    await child.exited;
  }
}

describe('test-environment cleanup', () => {
  afterEach(() => {
    // Remove any tracked leftovers that manual mkdtemp created during the test.
    // Our wrapper tracks them, so clean explicitly for determinism.
    for (const dir of Array.from(trackSet)) {
      // Only remove dirs under os.tmpdir() that are not the bootstrapped home.
      // We keep the bootstrapped home alive (CCS_TEST_BOOTSTRAP_HOME).
      if (dir === process.env.CCS_TEST_BOOTSTRAP_HOME) continue;
      try {
        fs.rmSync(dir, { recursive: true, force: true });
      } catch {}
      trackSet.delete(dir);
    }
  });

  it('creates a tracked home with a pid marker', () => {
    const home = mod._createIsolatedTestHome('ccs-test-home-marker-');
    expect(fs.existsSync(home)).toBe(true);
    expect(trackSet.has(home)).toBe(true);
    const marker = path.join(home, '.aac-test-pid');
    expect(fs.existsSync(marker)).toBe(true);
    expect(fs.readFileSync(marker, 'utf8').trim()).toBe(String(process.pid));
    const cachePath = path.join(home, '.cache');
    expect(fs.existsSync(cachePath)).toBe(true);
    expect(fs.lstatSync(cachePath).isSymbolicLink()).toBe(false);
    // Cleanup manually for this test
    fs.rmSync(home, { recursive: true, force: true });
    trackSet.delete(home);
  });

  it('points package caches at one shared folder outside temp homes', () => {
    const shared = getShared();
    expect(process.env.BUN_INSTALL_CACHE_DIR).toBe(path.join(shared, 'bun-install'));
    expect(process.env.npm_config_cache).toBe(path.join(shared, 'npm-cache'));
    // XDG_CACHE_HOME stays per-home for isolation (see ensureSharedCache comment).
    expect(process.env.XDG_CACHE_HOME).not.toBe(path.join(shared, 'xdg-cache'));
    // Outside every test home (a CI run may itself use a temp HOME, so /tmp alone proves nothing).
    expect(shared).not.toMatch(/ccs-test(?:-home)?-/);
    // Shared root must contain only package caches, not test homes
    expect(fs.existsSync(shared)).toBe(true);
    expect(
      shared.endsWith(path.join('.cache', 'aac-test-shared-cache')) ||
        shared === process.env.AAC_TEST_SHARED_CACHE
    ).toBe(true);
  });

  it('double cleanup is harmless', () => {
    const env = mod.createTestEnvironment();
    expect(fs.existsSync(env.testHome)).toBe(true);
    env.cleanup();
    expect(fs.existsSync(env.testHome)).toBe(false);
    // Second call must not throw
    env.cleanup();
    expect(fs.existsSync(env.testHome)).toBe(false);
  });

  it('child process that exits normally leaves no folder behind', async () => {
    const home = await runChildThatCreatesHome();
    expect(home).toBeTruthy();
    expect(fs.existsSync(home)).toBe(false);
  });

  it('child killed with SIGINT leaves no folder behind', async () => {
    const home = await runChildThatCreatesHome('SIGINT');
    expect(fs.existsSync(home)).toBe(false);
  });

  it('rejects signal cleanup when the child exits before creating a home', async () => {
    await expect(runChildThatCreatesHome('SIGTERM', {
      ...process.env,
      NODE_OPTIONS: '--require aac-test-missing-cleanup-child-module',
    })).rejects.toThrow('Cleanup child did not report a ready test home');
  });

  it('child killed with SIGTERM leaves no folder behind', async () => {
    const home = await runChildThatCreatesHome('SIGTERM');
    expect(fs.existsSync(home)).toBe(false);
  });

  it('sweep removes only stale folders whose owner is dead', () => {
    // Point TMPDIR at a folder of this test's own: the sweep reads `os.tmpdir()` when it runs, so
    // the count and the survivors are the ones planted here and not whatever another suite on the
    // machine happened to leave behind (TEST-AUDIT U-6).
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-sweep-root-'));
    const savedTmp = process.env.TMPDIR;
    process.env.TMPDIR = root;
    expect(os.tmpdir()).toBe(root);
    const tmp = root;
    const deadPid = 999999;
    const alivePid = process.pid;
    function makeDir(prefix: string, pid: number, ageHours: number) {
      const dir = fs.mkdtempSync(path.join(tmp, prefix));
      // If create went via wrapper, it already has a marker. Overwrite with desired pid.
      fs.writeFileSync(path.join(dir, '.aac-test-pid'), String(pid));
      if (ageHours > 0) {
        const old = new Date(Date.now() - ageHours * 60 * 60 * 1000);
        fs.utimesSync(dir, old, old);
      }
      return dir;
    }
    const staleDead = makeDir('ccs-test-home-stale-', deadPid, 7);
    const staleAlive = makeDir('ccs-test-home-stale-alive-', alivePid, 7);
    const freshDead = makeDir('ccs-test-home-fresh-', deadPid, 0);
    const staleOtherPrefix = makeDir('ccs-test-stale-', deadPid, 7);
    const freshOther = makeDir('aac-should-not-sweep-', deadPid, 7);
    // The helper's wrapper may have added these to tracked set; keep them for sweep check
    try {
      const removed = sweep();
      // Exactly the two the sweep owns and whose owner is dead; nothing else can be in this root.
      expect(removed).toBe(2);
      expect(fs.existsSync(staleDead)).toBe(false);
      expect(fs.existsSync(staleOtherPrefix)).toBe(false);
      expect(fs.existsSync(staleAlive)).toBe(true);
      expect(fs.existsSync(freshDead)).toBe(true);
      // Prefix that sweep does not cover must stay
      expect(fs.existsSync(freshOther)).toBe(true);
    } finally {
      for (const d of [staleAlive, freshDead, freshOther]) {
        try {
          fs.rmSync(d, { recursive: true, force: true });
        } catch {}
        trackSet.delete(d);
      }
      if (savedTmp === undefined) delete process.env.TMPDIR;
      else process.env.TMPDIR = savedTmp;
      fs.rmSync(root, { recursive: true, force: true });
    }
  });

  it('sweep ignores fresh folders and alive owners', () => {
    const tmp = os.tmpdir();
    function makeDir(prefix: string, pid: number, ageHours: number) {
      const dir = fs.mkdtempSync(path.join(tmp, prefix));
      fs.writeFileSync(path.join(dir, '.aac-test-pid'), String(pid));
      if (ageHours > 0) {
        const old = new Date(Date.now() - ageHours * 60 * 60 * 1000);
        fs.utimesSync(dir, old, old);
      }
      return dir;
    }
    // Two survivors for two different reasons: a fresh folder whose owner is dead, and a stale folder whose
    // owner is this (alive) process. The old fixture wrote a dead pid into both names, so "alive owners" was
    // never exercised and the survivor assertion only repeated the existence check it had just made.
    const freshDead = makeDir('ccs-test-home-fresh2-', 999999, 0);
    const staleAlive = makeDir('ccs-test-home-alive2-', process.pid, 7);
    const keep = [freshDead, staleAlive];
    try {
      sweep();
      expect(fs.existsSync(freshDead)).toBe(true);
      expect(fs.existsSync(staleAlive)).toBe(true);
      // A third folder the same sweep must remove, so the survivors above are not just a sweep that did
      // nothing: stale plus a dead owner.
      const staleDead = makeDir('ccs-test-home-dead2-', 999999, 7);
      try {
        expect(sweep()).toBeGreaterThanOrEqual(1);
        expect(fs.existsSync(staleDead)).toBe(false);
        expect(fs.existsSync(freshDead)).toBe(true);
        expect(fs.existsSync(staleAlive)).toBe(true);
      } finally {
        fs.rmSync(staleDead, { recursive: true, force: true });
        trackSet.delete(staleDead);
      }
    } finally {
      for (const dir of keep) {
        fs.rmSync(dir, { recursive: true, force: true });
        trackSet.delete(dir);
      }
    }
  });
});
