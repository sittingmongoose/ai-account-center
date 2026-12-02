import { describe, expect, it } from 'bun:test';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const script = path.resolve(import.meta.dir, '../../spec/inventory.mjs');

/** The inventory script copied outside any checkout, as an owned build copy or a tarball has it. */
function runOutsideCheckout() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-inventory-'));
  try {
    const copy = path.join(dir, 'tests', 'spec', 'inventory.mjs');
    fs.mkdirSync(path.dirname(copy), { recursive: true });
    fs.copyFileSync(script, copy);
    return spawnSync(process.execPath, [copy], {
      cwd: dir,
      encoding: 'utf8',
      // Nothing above the temporary folder may answer as a repository (a temp dir can sit inside one).
      env: { ...process.env, GIT_CEILING_DIRECTORIES: path.dirname(dir) },
    });
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

/** Tool-issue l5-transport-T8: an owned non-Git build copy failed here with a bare `Command failed`. */
describe('tests/spec/inventory.mjs outside a Git checkout', () => {
  it('names the checkout it needs instead of failing inside execFileSync', () => {
    const result = runOutsideCheckout();
    expect(result.status).toBe(1);
    expect(result.stderr).toContain('inventory: needs a Git checkout at');
    expect(result.stderr).not.toContain('Command failed');
    expect(result.stdout).toBe('');
  });
});

/**
 * The inventory script in an ignored copy inside another checkout (review round 1). Git answers for the outer
 * repository and its file list holds nothing under the ignored copy, so the copy listed 0 test files and
 * validated an empty inventory.
 */
function runInIgnoredBuildCopy() {
  const outer = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-inventory-nested-'));
  const copy = path.join(outer, 'build-copy', 'tests', 'spec', 'inventory.mjs');
  const written = path.join(outer, 'build-copy', 'tests', 'spec', 'test-inventory.json');
  try {
    const init = spawnSync('git', ['init', '--quiet'], { cwd: outer, encoding: 'utf8' });
    expect(init.status).toBe(0);
    fs.writeFileSync(path.join(outer, '.gitignore'), 'build-copy/\n');
    fs.mkdirSync(path.join(outer, 'tests', 'spec'), { recursive: true });
    fs.writeFileSync(
      path.join(outer, 'tests', 'spec', 'fixture.test.mjs'),
      "import { test } from 'node:test';\ntest('a file the outer checkout tracks', () => {});\n"
    );
    fs.mkdirSync(path.dirname(copy), { recursive: true });
    fs.copyFileSync(script, copy);
    const result = spawnSync(process.execPath, [copy, '--regenerate'], {
      cwd: path.join(outer, 'build-copy'),
      encoding: 'utf8',
      // Nothing above the temporary folder may answer as a repository (a temp dir can sit inside one).
      env: { ...process.env, GIT_CEILING_DIRECTORIES: path.dirname(outer) },
    });
    return { result, written: fs.existsSync(written) };
  } finally {
    fs.rmSync(outer, { recursive: true, force: true });
  }
}

describe('tests/spec/inventory.mjs in an ignored build copy inside a checkout', () => {
  it('needs the copy to be its own checkout instead of validating an empty inventory', () => {
    const { result, written } = runInIgnoredBuildCopy();
    expect(result.status).toBe(1);
    expect(result.stderr).toContain('inventory: needs a Git checkout at');
    expect(result.stderr).not.toContain('Command failed');
    expect(result.stdout).toBe('');
    expect(written).toBe(false);
  });
});

it('inventories a browser check nested outside the checks directory', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-inventory-browser-'));
  try {
    expect(spawnSync('git', ['init', '--quiet'], { cwd: dir }).status).toBe(0);
    const copy = path.join(dir, 'tests/spec/inventory.mjs');
    const check = 'web-dashboard/tests/browser/upgrade/nested/reload.check.mjs';
    fs.mkdirSync(path.dirname(copy), { recursive: true });
    fs.copyFileSync(script, copy);
    fs.mkdirSync(path.dirname(path.join(dir, check)), { recursive: true });
    fs.writeFileSync(path.join(dir, check), 'export const tests = {};\n');
    fs.writeFileSync(path.join(dir, path.dirname(check), 'fixture.mjs'), '');
    expect(spawnSync(process.execPath, [copy, '--regenerate'], { cwd: dir }).status).toBe(0);

    const inventory = JSON.parse(fs.readFileSync(path.join(dir, 'tests/spec/test-inventory.json'), 'utf8'));
    expect(inventory.tests.map(({ file }: { file: string }) => file)).toEqual([check]);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
