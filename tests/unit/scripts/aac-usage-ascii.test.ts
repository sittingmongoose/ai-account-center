import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { afterAll, beforeAll, describe, expect, it } from 'bun:test';

const reader = path.resolve('scripts/agent-usage/aac-usage');

describe('the aac-usage reader prints plain ASCII', () => {
  let folder: string;

  beforeAll(() => {
    folder = mkdtempSync(path.join(tmpdir(), 'aac-usage-ascii-'));
    const now = new Date().toISOString();
    writeFileSync(path.join(folder, 'usage.json'), JSON.stringify({ generatedAt: now, staleAfterSeconds: 300 }));
    writeFileSync(
      path.join(folder, 'history.json'),
      JSON.stringify({
        generatedAt: now,
        series: [
          {
            provider: 'antigravity',
            label: 'Punctuation',
            windowLabel: '“Gemini Models · Weekly” — five_hour…',
            points: [[now, 12.5, 87.5]],
          },
          {
            provider: 'muse',
            label: 'Adjacent',
            windowLabel: '“Done…” —— “★”',
            points: [[now, 1, 99]],
          },
        ],
      }),
    );
  });

  afterAll(() => {
    rmSync(folder, { recursive: true, force: true });
  });

  it('turns common punctuation into ASCII marks and keeps the escape for anything else', () => {
    const result = spawnSync('python3', [reader, 'history', '--dir', folder], { encoding: 'utf8' });
    expect(result.stderr).toBe('');
    expect(result.status).toBe(0);
    expect(result.stdout).toContain('"Gemini Models - Weekly" - five_hour...');
    expect(result.stdout).toContain('"Done..." -- "\\u2605":');
    expect([...result.stdout].every((character) => character.charCodeAt(0) < 128)).toBe(true);
  });
});
