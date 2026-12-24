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
const LINUX = { triple: 'x86_64-unknown-linux-gnu', ext: '' };
const MAC = { triple: 'aarch64-apple-darwin', ext: '' };
const WINDOWS = { triple: 'x86_64-pc-windows-msvc', ext: '.exe' };
const TARGETS = [LINUX, MAC, WINDOWS];

type Lab = { root: string; live: string; got: string; source: string; bin: string };
type Program = (typeof PROGRAMS)[number];
type Facts = { glibc?: string; dlls?: string[]; macho?: Buffer };

const labs: string[] = [];
setDefaultTimeout(TEST_TIMEOUT_MS);
installProcessGroupCleanup();
afterEach(() => {
  for (const root of labs.splice(0)) fs.rmSync(root, { recursive: true, force: true });
});

function macho(arch: 'arm64' | 'x86_64', minos: string): Buffer {
  const cpu = arch === 'arm64' ? 0x0100000c : 0x01000007;
  const [major, minor] = minos.split('.').map(Number);
  const version = (major << 16) | (minor << 8);
  const header = Buffer.alloc(32);
  header.writeUInt32LE(0xfeedfacf, 0);
  header.writeInt32LE(cpu, 4);
  header.writeUInt32LE(2, 12);
  header.writeUInt32LE(1, 16);
  header.writeUInt32LE(24, 20);
  const command = Buffer.alloc(24);
  command.writeUInt32LE(0x32, 0);
  command.writeUInt32LE(24, 4);
  command.writeUInt32LE(1, 8);
  command.writeUInt32LE(version, 12);
  command.writeUInt32LE(version, 16);
  return Buffer.concat([header, command]);
}

function bytesFor(triple: string, program: Program, tag: string, facts: Facts): Buffer {
  if (facts.macho) return facts.macho;
  return Buffer.from(`${tag} ${triple} ${program.name}\n`);
}

function note(target: string, program: Program, bytes: Buffer) {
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

function sidecar(file: string, facts: Facts) {
  fs.writeFileSync(`${file}.nm`, JSON.stringify({ glibc: facts.glibc ?? '', dlls: facts.dlls ?? [] }));
}

function writePrograms(root: string, target: { triple: string; ext: string }, tag: string, factsOf: (program: Program) => Facts) {
  for (const program of PROGRAMS) {
    const dir = path.join(root, target.triple, program.slot);
    fs.mkdirSync(dir, { recursive: true });
    const file = path.join(dir, `${program.name}${target.ext}`);
    const facts = factsOf(program);
    const bytes = bytesFor(target.triple, program, tag, facts);
    fs.writeFileSync(file, bytes, { mode: 0o755 });
    fs.writeFileSync(`${file}.json`, `${JSON.stringify(note(target.triple, program, bytes), null, 2)}\n`);
    if (target.triple !== MAC.triple) sidecar(file, facts);
  }
  if (target.triple === MAC.triple) {
    fs.writeFileSync(
      path.join(root, MAC.triple, 'codesign.txt'),
      PROGRAMS.map(
        (program) =>
          `${program.name} ${createHash('sha256')
            .update(fs.readFileSync(path.join(root, MAC.triple, program.slot, `${program.name}${target.ext}`)))
            .digest('hex')} passes\n`
      ).join('')
    );
  }
}

const liveFacts = (program: Program): Facts => {
  if (program.slot === 'agent') return { macho: macho('arm64', '11.0'), glibc: '2.34', dlls: ['kernel32.dll', 'ntdll.dll'] };
  return { macho: macho('arm64', '11.0'), glibc: '2.34', dlls: ['kernel32.dll'] };
};

function makeLab(): Lab {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-release-programs-'));
  labs.push(root);
  const live = path.join(root, 'live');
  const got = path.join(root, 'got');
  const bin = path.join(root, 'bin');
  fs.mkdirSync(bin);
  for (const target of TARGETS) {
    writePrograms(live, target, 'in use', liveFacts);
    writePrograms(got, target, 'just built', liveFacts);
  }
  const source = path.join(root, 'hashes.txt');
  fs.writeFileSync(
    source,
    PROGRAMS.map((program) => `a1b2c3d4e5 ${program.slot} ${program.source}\n`).join('')
  );
  fs.writeFileSync(
    path.join(bin, 'objdump'),
    `#!/bin/sh
mode=$1
file=$2
[ -f "$file.nm" ] || exit 0
case "$mode" in
  -T) glibc=$(sed -n 's/.*"glibc":"\\([^"]*\\)".*/\\1/p' "$file.nm"); [ -n "$glibc" ] && echo "0000000000 A GLIBC_$glibc" ;;
  -p) sed -n 's/.*"dlls":\\[\\([^]]*\\)\\].*/\\1/p' "$file.nm" | tr ',' '\\n' | tr -d '" ' | sed '/^$/d' | sed 's/^/DLL Name: /' ;;
esac
exit 0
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

const macFile = (lab: Lab, program: Program) =>
  path.join(lab.got, MAC.triple, program.slot, `${program.name}${MAC.ext}`);

function rewrite(lab: Lab, file: string, bytes: Buffer, program: Program) {
  fs.writeFileSync(file, bytes, { mode: 0o755 });
  fs.writeFileSync(`${file}.json`, `${JSON.stringify(note(MAC.triple, program, bytes), null, 2)}\n`);
}

describe('the release programs check', () => {
  test('accepts the nine programs when every note agrees', async () => {
    const lab = makeLab();
    const done = await check(lab, false);
    expect(done.stdout).toContain('RELEASE_PROGRAMS_CHECK_OK nine programs');
    expect(done.stdout).toContain('is arm64 on macOS 11.0 and up');
  });

  test('refuses a note whose hash does not match the program', async () => {
    const lab = makeLab();
    const file = path.join(lab.got, LINUX.triple, 'agent', 'aac-agent.json');
    const written = JSON.parse(fs.readFileSync(file, 'utf8'));
    written.sha256 = '0'.repeat(64);
    fs.writeFileSync(file, `${JSON.stringify(written, null, 2)}\n`);
    const done = await check(lab);
    expect(done.status).not.toBe(0);
    expect(done.stdout).toContain('its note says');
  });

  test('refuses a missing program', async () => {
    const lab = makeLab();
    fs.rmSync(path.join(lab.got, WINDOWS.triple, 'usage', 'aac-usage-scan.exe'));
    const done = await check(lab);
    expect(done.status).not.toBe(0);
    expect(done.stdout).toContain('x86_64-pc-windows-msvc aac-usage-scan is missing');
  });

  test('refuses a program that needs a newer glibc than the live one', async () => {
    const lab = makeLab();
    const file = path.join(lab.got, LINUX.triple, 'agent', 'aac-agent');
    const bytes = fs.readFileSync(file);
    sidecar(file, { glibc: '2.99' });
    rewrite(lab, file, bytes, PROGRAMS[0]);
    const done = await check(lab);
    expect(done.status).not.toBe(0);
    expect(done.stdout).toContain('needs glibc 2.99, newer than the live program');
  });

  test('refuses a mac program that names a newer minimum macOS', async () => {
    const lab = makeLab();
    rewrite(lab, macFile(lab, PROGRAMS[0]), macho('arm64', '26.0'), PROGRAMS[0]);
    const done = await check(lab);
    expect(done.status).not.toBe(0);
    expect(done.stdout).toContain('needs macOS 26.0, newer than the live program');
  });

  test('refuses a mac program that is not arm64', async () => {
    const lab = makeLab();
    rewrite(lab, macFile(lab, PROGRAMS[1]), macho('x86_64', '11.0'), PROGRAMS[1]);
    const done = await check(lab);
    expect(done.status).not.toBe(0);
    expect(done.stdout).toContain('is x86_64, not arm64');
  });

  test('refuses a mac program whose codesign line is missing', async () => {
    const lab = makeLab();
    const line = path.join(lab.got, MAC.triple, 'codesign.txt');
    const kept = fs.readFileSync(line, 'utf8').split('\n').filter((row) => !row.startsWith('aac-usage-scan'));
    fs.writeFileSync(line, kept.join('\n'));
    const done = await check(lab);
    expect(done.status).not.toBe(0);
    expect(done.stdout).toContain('aac-usage-scan is not recorded as passing codesign -v');
  });

  test('refuses a codesign line that names no sha256, and one that names another build', async () => {
    const lab = makeLab();
    const line = path.join(lab.got, MAC.triple, 'codesign.txt');
    const digestOf = (program: Program) =>
      createHash('sha256').update(fs.readFileSync(macFile(lab, program))).digest('hex');
    const otherBuildDigest = createHash('sha256').update('aac-agent, built somewhere else').digest('hex');

    fs.writeFileSync(line, PROGRAMS.map((program) => `${program.name} passes\n`).join(''));
    const withoutHash = await check(lab);
    expect(withoutHash.status).not.toBe(0);
    expect(withoutHash.stdout).toContain('aac-agent is not recorded as passing codesign -v');

    fs.writeFileSync(
      line,
      PROGRAMS.map(
        (program) =>
          `${program.name} ${program.name === 'aac-agent' ? otherBuildDigest : digestOf(program)} passes\n`
      ).join('')
    );
    const otherBuild = await check(lab);
    expect(otherBuild.status).not.toBe(0);
    expect(otherBuild.stdout).toContain('aac-agent is recorded as passing codesign -v as');
    expect(otherBuild.stdout).toContain('a line of another build');
  });

  test('refuses one DLL more than the live program, and keeps quiet about the imports', async () => {
    const lab = makeLab();
    const file = path.join(lab.got, WINDOWS.triple, 'agent', 'aac-agent.exe');
    sidecar(file, { dlls: ['kernel32.dll', 'ntdll.dll', 'weird.dll'] });
    const done = await check(lab);
    expect(done.status).not.toBe(0);
    expect(done.stdout).toContain('imports weird.dll, which the live program does not');
    expect(done.stdout).not.toContain('[OK] x86_64-pc-windows-msvc aac-agent imports');
  });

  test('refuses when objdump prints nothing', async () => {
    const lab = makeLab();
    fs.rmSync(path.join(lab.got, WINDOWS.triple, 'cursor', 'aac-cursor-account.exe.nm'));
    const done = await check(lab);
    expect(done.status).not.toBe(0);
    expect(done.stdout).toContain('imports no DLL that could be read');
    expect(done.stdout).not.toContain('[OK] x86_64-pc-windows-msvc aac-cursor-account imports');
  });

  test('refuses when the live program cannot be read', async () => {
    const lab = makeLab();
    fs.rmSync(path.join(lab.live, LINUX.triple, 'agent', 'aac-agent.nm'));
    const done = await check(lab);
    expect(done.status).not.toBe(0);
    expect(done.stdout).toContain('the live program names no glibc version that could be read');
  });
});
