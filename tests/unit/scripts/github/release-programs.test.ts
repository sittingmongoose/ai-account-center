import { afterEach, describe, expect, setDefaultTimeout, test } from 'bun:test';
import { createHash } from 'node:crypto';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import { TEST_TIMEOUT_MS, installProcessGroupCleanup, runChecked } from './bounded-subprocess';

const repoRoot = path.resolve(import.meta.dir, '../../../..');
const tool = path.join(repoRoot, 'scripts/github/release-programs-check');

const PROGRAMS = [
  { slot: 'agent', name: 'aac-agent', protocol: 1, source: '4b94eed67ea4e123' },
  { slot: 'cursor', name: 'aac-cursor-account', protocol: 3, source: '45b17f2658d90728' },
  { slot: 'usage', name: 'aac-usage-scan', protocol: 3, source: '139ed6e01f74e786' },
];
const TARGETS = [
  { triple: 'x86_64-unknown-linux-gnu', ext: '' },
  { triple: 'aarch64-apple-darwin', ext: '' },
  { triple: 'x86_64-pc-windows-msvc', ext: '.exe' },
];

type Lab = { root: string; live: string; got: string; source: string; bin: string };

const labs: string[] = [];
setDefaultTimeout(TEST_TIMEOUT_MS);
installProcessGroupCleanup();
afterEach(() => {
  for (const root of labs.splice(0)) fs.rmSync(root, { recursive: true, force: true });
});

function note(target: string, program: (typeof PROGRAMS)[number], bytes: Buffer) {
  return {
    target,
    sha256: createHash('sha256').update(bytes).digest('hex'),
    size: bytes.length,
    sourceSha256: `${program.source}0000000000000000000000000000000000000000000000000`,
    version: '0.1.0',
    protocol: program.protocol,
    rustc: 'rustc 1.99.1',
    builtAt: '2026-12-24T00:00:00.000Z',
  };
}

function writePrograms(root: string, target: string, ext: string, tag: string) {
  for (const program of PROGRAMS) {
    const dir = path.join(root, target, program.slot);
    fs.mkdirSync(dir, { recursive: true });
    const file = path.join(dir, `${program.name}${ext}`);
    const bytes = Buffer.from(`${tag} ${target} ${program.name}\n`);
    fs.writeFileSync(file, bytes, { mode: 0o755 });
    fs.writeFileSync(`${file}.json`, `${JSON.stringify(note(target, program, bytes), null, 2)}\n`);
  }
}

function makeLab(newGlibc: string, liveGlibc: string): Lab {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-release-programs-'));
  labs.push(root);
  const live = path.join(root, 'live');
  const got = path.join(root, 'got');
  const bin = path.join(root, 'bin');
  fs.mkdirSync(bin);
  for (const { triple, ext } of TARGETS) {
    writePrograms(live, triple, ext, 'in use');
    writePrograms(got, triple, ext, 'just built');
  }
  const source = path.join(root, 'hashes.txt');
  fs.writeFileSync(
    source,
    PROGRAMS.map((program) => `a1b2c3d4e5 ${program.slot} ${program.source}\n`).join('')
  );
  fs.writeFileSync(
    path.join(bin, 'objdump'),
    `#!/bin/sh
case "$1" in
  -T) case "$2" in "${got}"*) echo "0000000000 A GLIBC_${newGlibc}" ;; *) echo "0000000000 A GLIBC_${liveGlibc}" ;; esac ;;
  -p) printf 'DLL Name: KERNEL32.dll\\nDLL Name: ntdll.dll\\n' ;;
esac
`,
    { mode: 0o755 }
  );
  return { root, live, got, source, bin };
}

async function check(lab: Lab, allowFailure = true) {
  return runChecked(
    tool,
    ['--folder', lab.got, '--source', lab.source, '--live', lab.live],
    { env: { PATH: `${lab.bin}:${process.env.PATH ?? ''}` }, allowFailure }
  );
}

describe('the release programs check', () => {
  test('accepts the nine programs when every note agrees', async () => {
    const lab = makeLab('2.34', '2.34');
    const done = await check(lab, false);
    expect(done.stdout).toContain('RELEASE_PROGRAMS_CHECK_OK nine programs');
    expect(done.stdout).toContain('x86_64-unknown-linux-gnu aac-agent needs 2.34');
  });

  test('refuses a note whose hash does not match the program', async () => {
    const lab = makeLab('2.34', '2.34');
    const file = path.join(lab.got, 'x86_64-unknown-linux-gnu', 'agent', 'aac-agent.json');
    const written = JSON.parse(fs.readFileSync(file, 'utf8'));
    written.sha256 = '0'.repeat(64);
    fs.writeFileSync(file, `${JSON.stringify(written, null, 2)}\n`);
    const done = await check(lab);
    expect(done.status).not.toBe(0);
    expect(done.stdout).toContain('its note says');
    expect(done.stdout).toContain('RELEASE_PROGRAMS_CHECK_REFUSED');
  });

  test('refuses a missing program', async () => {
    const lab = makeLab('2.34', '2.34');
    const file = path.join(lab.got, 'x86_64-pc-windows-msvc', 'usage', 'aac-usage-scan.exe');
    fs.rmSync(file);
    const done = await check(lab);
    expect(done.status).not.toBe(0);
    expect(done.stdout).toContain('x86_64-pc-windows-msvc aac-usage-scan is missing');
  });

  test('refuses a program that needs a newer glibc than the live one', async () => {
    const lab = makeLab('2.99', '2.34');
    const done = await check(lab);
    expect(done.status).not.toBe(0);
    expect(done.stdout).toContain('needs 2.99, newer than the live program');
  });
});
