import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { afterAll, beforeAll, describe, expect, it } from 'bun:test';

const reader = path.resolve('scripts/agent-usage/aac-usage');
const commandMs = 10_000;
const caseMs = 4 * commandMs;

function runReader(args: string[]) {
  const result = spawnSync('python3', [reader, ...args], { encoding: 'utf8', timeout: commandMs });
  const command = `aac-usage ${args.join(' ')}`;
  const clean = `${command} exited 0 within ${commandMs / 1000} seconds with nothing on stderr`;
  const outcome =
    result.error || result.status !== 0 || result.stderr !== ''
      ? `${command}: ${result.error?.message ?? 'ran'}, exit ${result.status}, signal ${result.signal}, stderr ${JSON.stringify(result.stderr)}`
      : clean;
  expect(outcome).toBe(clean);
  return result;
}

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
    writeFileSync(
      path.join(folder, 'machines.json'),
      JSON.stringify({
        version: 1,
        generatedAt: now,
        readEverySeconds: 60,
        staleAfterSeconds: 300,
        machines: [
          {
            id: 'vm',
            label: 'Ubuntu VM',
            readAt: now,
            stale: false,
            cpu: { cores: 8, busyPercent: 23, load1: 1.5 },
            memory: { availableBytes: 8 * 1024 ** 3, totalBytes: 32 * 1024 ** 3, usedPercent: 75 },
            disk: { freeBytes: 100 * 1024 ** 3, totalBytes: 400 * 1024 ** 3, usedPercent: 75 },
            problems: [],
          },
          {
            id: 'mac',
            label: 'Mac',
            readAt: new Date(Date.parse(now) - 600_000).toISOString(),
            stale: true,
            cpu: { cores: null, busyPercent: null, load1: null },
            memory: null,
            disk: null,
            problems: ['The machine did not answer.'],
          },
          {
            id: 'nas1',
            label: 'Nas1',
            readAt: new Date(Date.parse(now) - 320_000).toISOString(),
            stale: false,
            cpu: { cores: 4, busyPercent: 5, load1: 0.2 },
            memory: null,
            disk: { freeBytes: 0, totalBytes: 0, usedPercent: null },
            problems: [],
          },
          {
            id: 'odroid',
            label: 'Odroid',
            readAt: new Date(Date.parse(now) - 20_000).toISOString(),
            stale: false,
            cpu: { cores: 8, busyPercent: 12, load1: 0.5, readAt: new Date(Date.parse(now) - 20_000).toISOString(), stale: false },
            memory: null,
            disk: {
              freeBytes: 100 * 1024 ** 3,
              totalBytes: 400 * 1024 ** 3,
              usedPercent: 75,
              readAt: new Date(Date.parse(now) - 600_000).toISOString(),
              stale: false,
            },
            problems: ['disk: The system disk could not be read.'],
          },
        ],
      }),
    );
  });

  afterAll(() => {
    rmSync(folder, { recursive: true, force: true });
  });

  it('keeps api_credits out of legacy history before search and formatting', () => {
    const old = mkdtempSync(path.join(folder, 'legacy-'));
    const generatedAt = new Date().toISOString();
    const series = [
      { window: 'api_credits', windowLabel: 'API credits', points: [[generatedAt, null, 42]] },
      { window: 'balance', windowLabel: 'Balance', points: [[generatedAt, null, 9]] },
      { window: 'other_credits', windowLabel: 'Credits', points: [[generatedAt, null, 3]] },
    ];
    const history = path.join(old, 'history.json');
    const bytes = JSON.stringify({ generatedAt, series });
    writeFileSync(history, bytes);
    writeFileSync(path.join(old, 'usage.json'), JSON.stringify({ generatedAt, staleAfterSeconds: 300 }));
    const args = ['history', '--dir', old, '--all'];
    expect(JSON.parse(runReader([...args, '--json']).stdout).series).toEqual(series.slice(1));
    const text = runReader(args).stdout;
    expect(text).toContain('Balance');
    expect(text).toContain('Credits');
    expect(text).not.toContain('API credits');
    expect(JSON.parse(runReader([...args, '--window', 'api_credits', '--json']).stdout).series).toEqual([]);
    expect(readFileSync(history, 'utf8')).toBe(bytes);
  }, caseMs);

  it('turns common punctuation into ASCII marks and keeps the escape for anything else', () => {
    const result = runReader(['history', '--dir', folder]);
    expect(result.stdout).toContain('"Gemini Models - Weekly" - five_hour...');
    expect(result.stdout).toContain('"Done..." -- "\\u2605":');
    expect([...result.stdout].every((character) => character.charCodeAt(0) < 128)).toBe(true);
  }, caseMs);

  it('lists every computer with its CPU, memory and disk and marks a stale one', () => {
    const result = runReader(['machines', '--dir', folder]);
    expect(result.stdout).toContain(
      'Ubuntu VM    cpu 23% busy of 8 cores  mem 8.0/32.0 GiB free (75% used)  disk 100.0/400.0 GiB free (75% used)  read',
    );
    expect(result.stdout).toContain('Mac          STALE: read 10m ago  problems: The machine did not answer.');
    expect(result.stdout).toContain('Nas1         cpu 5% busy of 4 cores  disk 0.0/0.0 GiB free (?% used)  STALE: read 5m ago');
    expect(result.stdout).toMatch(
      /Odroid {7}cpu 12% busy of 8 cores {2}disk 100\.0\/400\.0 GiB free \(75% used\) \(STALE: kept from a reading 10m ago\) {2}read \d+s ago/,
    );
    const only = runReader(['machines', '--dir', folder, '--machine', 'mac', '--json']);
    expect(JSON.parse(only.stdout).machines.map((row: { id: string }) => row.id)).toEqual(['mac']);
    const all = runReader(['machines', '--dir', folder, '--json']);
    const rows = JSON.parse(all.stdout).machines as Array<{ id: string; stale: boolean; disk?: { stale: boolean } }>;
    expect(rows.find((row) => row.id === 'nas1')?.stale).toBe(true);
    expect(rows.find((row) => row.id === 'odroid')?.stale).toBe(false);
    expect(rows.find((row) => row.id === 'odroid')?.disk?.stale).toBe(true);
  }, caseMs);

  it('prints every graphics card, leaves out what the card does not report and marks an old reading', () => {
    const cards = mkdtempSync(path.join(folder, 'cards-'));
    const ago = (ms: number) => new Date(Date.now() - ms).toISOString();
    const card = (over: object) => ({
      name: 'Quadro P1000',
      busyPercent: 0,
      memoryFreeBytes: 3 * 1024 ** 3,
      memoryTotalBytes: 4 * 1024 ** 3,
      temperatureC: 44,
      readAt: ago(30_000),
      stale: false,
      ...over,
    });
    const unknown = { busyPercent: null, memoryFreeBytes: null, memoryTotalBytes: null, temperatureC: null };
    const row = (id: string, gpus: object[] | null) => ({ id, label: id, readAt: ago(5_000), stale: false, gpus });
    writeFileSync(
      path.join(cards, 'machines.json'),
      JSON.stringify({
        version: 1,
        generatedAt: ago(0),
        readEverySeconds: 60,
        staleAfterSeconds: 300,
        machines: [
          row('vm', [card({}), card({ name: 'RTX 3090', ...unknown })]),
          row('windows', [card({ readAt: ago(600_000) })]),
          row('nas1', null),
          row('odroid', []),
        ],
      }),
    );
    const text = runReader(['machines', '--dir', cards]).stdout;
    expect(text).toMatch(
      /vm {11}gpu Quadro P1000 0% busy, 3\.0\/4\.0 GiB free, 44 C {2}gpu RTX 3090 busy not reported {2}read \d+s ago\n/,
    );
    expect(text).toMatch(/windows .*gpu Quadro P1000 0% busy, .*44 C \(STALE: read 10m ago\) {2}read \d+s ago\n/);
    expect(text).toMatch(/nas1 {9}read \d+s ago\n/);
    expect(text).toMatch(/odroid {7}read \d+s ago\n/);
    const rows = JSON.parse(runReader(['machines', '--dir', cards, '--json']).stdout).machines;
    expect(rows[1].gpus[0].stale).toBe(true);
    expect(rows[2].gpus).toBeNull();
    expect(rows[3].gpus).toEqual([]);
  }, caseMs);
});
