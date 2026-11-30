const { describe, expect, test } = require('bun:test');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const { check, freeGb } = require('../../../scripts/scratch-space.js');

const script = path.resolve(__dirname, '../../../scripts/scratch-space.js');

/** A scratch folder with a small and a large entry, plus a symlink a walk must not follow. */
function scratch() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-scratch-'));
  fs.mkdirSync(path.join(dir, 'small'));
  fs.writeFileSync(path.join(dir, 'small', 'one.bin'), Buffer.alloc(1024));
  fs.mkdirSync(path.join(dir, 'big', 'nested'), { recursive: true });
  fs.writeFileSync(path.join(dir, 'big', 'nested', 'many.bin'), Buffer.alloc(8 * 1024));
  fs.symlinkSync(path.join(dir, 'big'), path.join(dir, 'link-to-big'));
  return dir;
}

describe('scratch-space', () => {
  test('a folder with room passes the requirement it is given', () => {
    const dir = scratch();
    try {
      const result = check({ dir, requireGb: 0 });
      expect(result.ok).toBe(true);
      expect(result.freeGb).toBeGreaterThan(0);
      // Free space moves between two reads on a busy machine; the check must report a reading, not a frozen one.
      expect(Math.abs(result.freeGb - freeGb(dir))).toBeLessThan(1);
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  test('a requirement the folder cannot meet fails and names the lane rule', () => {
    const dir = scratch();
    try {
      expect(check({ dir, requireGb: 1e6 }).ok).toBe(false);
      const run = spawnSync(process.execPath, [script, '--path', dir, '--require', '1000000'], {
        encoding: 'utf8',
      });
      expect(run.status).toBe(1);
      expect(run.stderr).toContain('~/aac-lanes');
      expect(run.stdout).toContain('GB free');
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  test('the report names the biggest entry first and never follows a symlink', () => {
    const dir = scratch();
    try {
      const result = check({ dir, requireGb: 0, top: 2 });
      expect(result.entries.map((entry: { name: string }) => entry.name)).toEqual(['big', 'small']);
      const run = spawnSync(process.execPath, [script, '--path', dir, '--require', '0'], {
        encoding: 'utf8',
      });
      expect(run.status).toBe(0);
      expect(run.stdout).toContain('big');
      expect(run.stdout).not.toContain('link-to-big');
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  test('an argument it does not know is refused instead of counted as free space', () => {
    const run = spawnSync(process.execPath, [script, '--requre', '2'], { encoding: 'utf8' });
    expect(run.status).toBe(1);
    expect(run.stderr).toContain('Usage:');
  });
});
