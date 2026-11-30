/**
 * A spec fixture must hand the spawned server its own home, not the developer's.
 * The M6 fixture used to strip `CCS_*` and keep the inherited `HOME`, so a spec run could read
 * the real `~/.claude`, `~/.codex` and `~/.ccs`. Round 2: it also kept the inherited
 * `XDG_RUNTIME_DIR`, which cut startup reads when it sweeps reset folders. Row 4: it also kept the
 * inherited `AAC_RUST_RUN_DIR`, which outranks `XDG_RUNTIME_DIR` on long socket paths.
 */
import { describe, expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fixtureEnvironment } from '../../spec/m6-rust-fixture';

const realHome = path.join(os.tmpdir(), 'aac-m6-real-home-sentinel');

/** Every home-shaped variable, pointing at the sentinel the way a real machine would. */
const sentinel: Record<string, string> = {
  HOME: realHome,
  USERPROFILE: realHome,
  APPDATA: path.join(realHome, 'AppData', 'Roaming'),
  LOCALAPPDATA: path.join(realHome, 'AppData', 'Local'),
  XDG_CONFIG_HOME: path.join(realHome, '.config'),
  XDG_DATA_HOME: path.join(realHome, '.local', 'share'),
  XDG_STATE_HOME: path.join(realHome, '.local', 'state'),
  XDG_CACHE_HOME: path.join(realHome, '.cache'),
  XDG_RUNTIME_DIR: path.join(realHome, 'run'),
  AAC_RUST_RUN_DIR: path.join(realHome, 'rust-run'),
  CODEX_HOME: path.join(realHome, '.codex'),
  CLAUDE_CONFIG_DIR: path.join(realHome, '.claude'),
};

function withFixtureHome(check: (home: string) => void) {
  const saved = new Map(Object.keys(sentinel).map((name) => [name, process.env[name]]));
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-m6-fixture-home-'));
  try {
    Object.assign(process.env, sentinel);
    check(home);
  } finally {
    for (const [name, value] of saved) {
      if (value === undefined) delete process.env[name];
      else process.env[name] = value;
    }
    fs.rmSync(home, { recursive: true, force: true });
  }
}

describe('fixtureEnvironment', () => {
  test('redirects every inherited home to the fixture home', () => {
    withFixtureHome((home) => {
      const environment = fixtureEnvironment(home);
      for (const [name, value] of Object.entries(sentinel)) {
        expect({ name, value: environment[name] }).not.toEqual({ name, value });
        expect({ name, under: environment[name]?.startsWith(home) }).toEqual({ name, under: true });
      }
      expect(environment.HOME).toBe(home);
      expect(environment.USERPROFILE).toBe(home);
    });
  });

  test('points the runtime folder at the fixture, not at the caller\'s', () => {
    withFixtureHome((home) => {
      const environment = fixtureEnvironment(home);
      const runtime = environment.XDG_RUNTIME_DIR ?? '';
      expect(runtime).toBe(path.join(home, 'run'));
      expect(fs.statSync(runtime).isDirectory()).toBe(true);
      expect(fs.statSync(runtime).mode & 0o077).toBe(0);
    });
  });

  test('still drops every CCS override', () => {
    withFixtureHome((home) => {
      process.env.CCS_HOME = path.join(realHome, '.ccs');
      process.env.CCS_DIR = path.join(realHome, '.ccs');
      try {
        const environment = fixtureEnvironment(home);
        expect(Object.keys(environment).filter((name) => name.startsWith('CCS_'))).toEqual([]);
      } finally {
        delete process.env.CCS_HOME;
        delete process.env.CCS_DIR;
      }
    });
  });

  test('a spawned process sees the fixture home as its own', () => {
    withFixtureHome((home) => {
      const printed = execFileSync(
        process.execPath,
        ['-e', 'process.stdout.write(require("node:os").homedir())'],
        { env: fixtureEnvironment(home), encoding: 'utf8', timeout: 20_000 }
      );
      expect(printed).toBe(home);
    });
  });
});
