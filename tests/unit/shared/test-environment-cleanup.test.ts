import { describe, expect, it, afterEach } from 'bun:test';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const helperPath = path.resolve(import.meta.dir, '../../shared/fixtures/test-environment.js');
const node = process.env.AAC_TEST_NODE_BINARY || 'node';
const helper = await import(helperPath);
const mod = helper.default ?? helper;

const trackSet = mod._tracked;
const getShared = mod._getSharedCacheRoot;
const sweep = mod._sweepStaleTestHomes;

async function runChildThatCreatesHome(signal?: NodeJS.Signals, env: NodeJS.ProcessEnv = process.env) {
  const script = `
    const m = require(${JSON.stringify(helperPath)});
    const home = m._createIsolatedTestHome();
    process.stdout.write(home + "\\n");
    process.stdout.write("READY\\n");
    // Keep alive until we receive signal or explicit exit
    ${signal ? 'setInterval(() => {}, 50);' : ''}
  `;
  if (!signal) {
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
    for (const dir of Array.from(trackSet)) {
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
    fs.rmSync(home, { recursive: true, force: true });
    trackSet.delete(home);
  });

  it('points package caches at one shared folder outside temp homes', () => {
    const shared = getShared();
    expect(process.env.BUN_INSTALL_CACHE_DIR).toBe(path.join(shared, 'bun-install'));
    expect(process.env.npm_config_cache).toBe(path.join(shared, 'npm-cache'));
    expect(process.env.XDG_CACHE_HOME).not.toBe(path.join(shared, 'xdg-cache'));
    expect(shared).not.toMatch(/ccs-test(?:-home)?-/);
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
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-sweep-root-'));
    const savedTmp = process.env.TMPDIR;
    process.env.TMPDIR = root;
    expect(os.tmpdir()).toBe(root);
    const tmp = root;
    const deadPid = 999999;
    const alivePid = process.pid;
    function makeDir(prefix: string, pid: number, ageHours: number) {
      const dir = fs.mkdtempSync(path.join(tmp, prefix));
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
    try {
      const removed = sweep();
      expect(removed).toBe(2);
      expect(fs.existsSync(staleDead)).toBe(false);
      expect(fs.existsSync(staleOtherPrefix)).toBe(false);
      expect(fs.existsSync(staleAlive)).toBe(true);
      expect(fs.existsSync(freshDead)).toBe(true);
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
    const freshDead = makeDir('ccs-test-home-fresh2-', 999999, 0);
    const staleAlive = makeDir('ccs-test-home-alive2-', process.pid, 7);
    const keep = [freshDead, staleAlive];
    try {
      sweep();
      expect(fs.existsSync(freshDead)).toBe(true);
      expect(fs.existsSync(staleAlive)).toBe(true);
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
