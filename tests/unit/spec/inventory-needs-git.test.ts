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
