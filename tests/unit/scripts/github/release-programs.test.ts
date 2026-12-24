import { afterEach, describe, expect, setDefaultTimeout, test } from 'bun:test';
import { createHash } from 'node:crypto';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import { TEST_TIMEOUT_MS, installProcessGroupCleanup, runChecked } from './bounded-subprocess';

const repoRoot = path.resolve(import.meta.dir, '../../../..');
const tool = path.join(repoRoot, 'scripts/github/release-programs-check');
const agenthash = path.join(repoRoot, 'scripts/github/agenthash.py');

const PROGRAMS = [
  { slot: 'agent', name: 'aac-agent', protocol: 1, source: '4b94eed67ea4e123' },
  { slot: 'cursor', name: 'aac-cursor-account', protocol: 3, source: '45b17f2658d90728' },
  { slot: 'usage', name: 'aac-usage-scan', protocol: 3, source: '139ed6e01f74e786' },
];
const LINUX = { triple: 'x86_64-unknown-linux-gnu', ext: '' };
const MAC = { triple: 'aarch64-apple-darwin', ext: '' };
const WINDOWS = { triple: 'x86_64-pc-windows-msvc', ext: '.exe' };
const TARGETS = [LINUX, MAC, WINDOWS];

type Slot = (typeof PROGRAMS)[number]['slot'];
type Sources = Record<Slot, string>;
type Lab = { root: string; live: string; got: string; source: string; bin: string; facts: string; sources: Sources };
type Program = (typeof PROGRAMS)[number];
type Facts = { glibc?: string; dlls?: string[]; macho?: Buffer };

const DEFAULT_SOURCES: Sources = { agent: PROGRAMS[0].source, cursor: PROGRAMS[1].source, usage: PROGRAMS[2].source };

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

function note(target: string, program: Program, bytes: Buffer, source: string) {
  return {
    target,
    sha256: createHash('sha256').update(bytes).digest('hex'),
    size: bytes.length,
    sourceSha256: `${source}0000000000000000000000000000000000000000000000000`,
    version: '0.1.0',
    protocol: program.protocol,
    rustc: 'rustc 1.99.1',
    builtAt: '2026-12-24T00:00:00.000Z',
  };
}

function factsOf(lab: Lab, file: string) {
  return path.join(lab.facts, createHash('sha256').update(fs.readFileSync(file)).digest('hex'));
}

function sidecar(lab: Lab, file: string, facts: Facts) {
  fs.writeFileSync(factsOf(lab, file), JSON.stringify({ glibc: facts.glibc ?? '', dlls: facts.dlls ?? [] }));
}

function writePrograms(
  lab: Lab,
  root: string,
  target: { triple: string; ext: string },
  tag: string,
  factsOf: (program: Program) => Facts
) {
  for (const program of PROGRAMS) {
    const dir = path.join(root, target.triple, program.slot);
    fs.mkdirSync(dir, { recursive: true });
    const file = path.join(dir, `${program.name}${target.ext}`);
    const facts = factsOf(program);
    const bytes = bytesFor(target.triple, program, tag, facts);
    fs.writeFileSync(file, bytes, { mode: 0o755 });
    fs.writeFileSync(`${file}.json`, `${JSON.stringify(note(target.triple, program, bytes, lab.sources[program.slot]), null, 2)}\n`);
    if (target.triple !== MAC.triple) sidecar(lab, file, facts);
  }
}

function codesignLines(folder: string) {
  return PROGRAMS.map(
    (program) =>
      `${program.name} ${createHash('sha256')
        .update(fs.readFileSync(path.join(folder, MAC.triple, program.slot, `${program.name}${MAC.ext}`)))
        .digest('hex')} passes\n`
  ).join('');
}

const liveFacts = (program: Program): Facts => {
  if (program.slot === 'agent') return { glibc: '2.34', dlls: ['kernel32.dll', 'ntdll.dll'] };
  return { glibc: '2.34', dlls: ['kernel32.dll'] };
};

const builtFacts = (program: Program): Facts => {
  if (program.slot === 'agent') return { glibc: '2.34', dlls: ['kernel32.dll', 'ntdll.dll'] };
  return { glibc: '2.34', dlls: ['kernel32.dll'] };
};

const macFacts = (program: Program): Facts => {
  void program;
  return { macho: macho('arm64', '11.0') };
};

function makeLab(sources: Sources = DEFAULT_SOURCES): Lab {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-release-programs-'));
  labs.push(root);
  const bin = path.join(root, 'bin');
  const facts = path.join(root, 'facts');
  fs.mkdirSync(bin);
  fs.mkdirSync(facts);
  const lab: Lab = {
    root,
    live: path.join(root, 'live'),
    got: path.join(root, 'got'),
    source: path.join(root, 'hashes.txt'),
    bin,
    facts,
    sources,
  };
  for (const target of TARGETS) {
    writePrograms(lab, lab.live, target, 'in use', target.triple === MAC.triple ? macFacts : liveFacts);
    writePrograms(lab, lab.got, target, 'just built', target.triple === MAC.triple ? macFacts : builtFacts);
  }
  fs.writeFileSync(path.join(lab.got, MAC.triple, 'codesign.txt'), codesignLines(lab.got));
  fs.writeFileSync(
    lab.source,
    PROGRAMS.map((program) => `a1b2c3d4e5 ${program.slot} ${sources[program.slot]}\n`).join('')
  );
  fs.writeFileSync(
    path.join(bin, 'objdump'),
    `#!/bin/sh
mode=$1
file=$2
sum=$(sha256sum "$file" 2>/dev/null | cut -d' ' -f1)
[ -n "$sum" ] || sum=$(shasum -a 256 "$file" 2>/dev/null | cut -d' ' -f1)
[ -n "$sum" ] || exit 0
side="$RELEASE_PROGRAMS_FACTS/$sum"
[ -f "$side" ] || exit 0
case "$mode" in
  -T) glibc=$(sed -n 's/.*"glibc":"\\([^"]*\\)".*/\\1/p' "$side"); [ -n "$glibc" ] && echo "0000000000 A GLIBC_$glibc" ;;
  -p) sed -n 's/.*"dlls":\\[\\([^]]*\\)\\].*/\\1/p' "$side" | tr ',' '\\n' | tr -d '" ' | sed '/^$/d' | sed 's/^/DLL Name: /' ;;
esac
exit 0
`,
    { mode: 0o755 }
  );
  return lab;
}

function envOf(lab: Lab) {
  return { PATH: `${lab.bin}:${process.env.PATH ?? ''}`, RELEASE_PROGRAMS_FACTS: lab.facts };
}

async function checkIn(lab: Lab, folders: string[], allowFailure = true) {
  const args = folders.flatMap((folder) => ['--folder', folder]);
  return runChecked(tool, [...args, '--source', lab.source, '--live', lab.live], { env: envOf(lab), allowFailure });
}

async function check(lab: Lab, allowFailure = true) {
  return checkIn(lab, [lab.got], allowFailure);
}

async function checkCommit(lab: Lab, commit: string, extra: string[] = [], allowFailure = true) {
  return runChecked(tool, ['--folder', lab.got, '--live', lab.live, ...extra, '--commit', commit], {
    env: envOf(lab),
    allowFailure,
  });
}

const macFile = (lab: Lab, program: Program) =>
  path.join(lab.got, MAC.triple, program.slot, `${program.name}${MAC.ext}`);

function rewrite(lab: Lab, file: string, bytes: Buffer, program: Program) {
  fs.writeFileSync(file, bytes, { mode: 0o755 });
  fs.writeFileSync(`${file}.json`, `${JSON.stringify(note(MAC.triple, program, bytes, lab.sources[program.slot]), null, 2)}\n`);
}

function foldPerSystem(lab: Lab) {
  const folders = {
    linux: path.join(lab.root, 'linux lane'),
    mac: path.join(lab.root, 'mac lane'),
    windows: path.join(lab.root, 'windows lane'),
  };
  const pairs = [
    [folders.linux, LINUX, builtFacts],
    [folders.mac, MAC, macFacts],
    [folders.windows, WINDOWS, builtFacts],
  ] as const;
  for (const [folder, target, facts] of pairs) {
    fs.mkdirSync(folder, { recursive: true });
    writePrograms(lab, folder, target, 'just built', facts);
  }
  fs.writeFileSync(path.join(folders.mac, MAC.triple, 'codesign.txt'), codesignLines(folders.mac));
  return folders;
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
    sidecar(lab, file, { glibc: '2.99' });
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
    sidecar(lab, file, { dlls: ['kernel32.dll', 'ntdll.dll', 'weird.dll'] });
    const done = await check(lab);
    expect(done.status).not.toBe(0);
    expect(done.stdout).toContain('imports weird.dll, which the live program does not');
    expect(done.stdout).not.toContain('[OK] x86_64-pc-windows-msvc aac-agent imports');
  });

  test('refuses when objdump prints nothing', async () => {
    const lab = makeLab();
    fs.rmSync(factsOf(lab, path.join(lab.got, WINDOWS.triple, 'cursor', 'aac-cursor-account.exe')));
    const done = await check(lab);
    expect(done.status).not.toBe(0);
    expect(done.stdout).toContain('imports no DLL that could be read');
    expect(done.stdout).not.toContain('[OK] x86_64-pc-windows-msvc aac-cursor-account imports');
  });

  test('refuses when the live program cannot be read', async () => {
    const lab = makeLab();
    fs.rmSync(factsOf(lab, path.join(lab.live, LINUX.triple, 'agent', 'aac-agent')));
    const done = await check(lab);
    expect(done.status).not.toBe(0);
    expect(done.stdout).toContain('the live program names no glibc version that could be read');
  });

  test('accepts one folder per system, and refuses one that comes back twice with both named', async () => {
    const lab = makeLab();
    const folders = foldPerSystem(lab);
    const once = await checkIn(lab, [folders.linux, folders.mac, folders.windows], false);
    expect(once.stdout).toContain('RELEASE_PROGRAMS_CHECK_OK nine programs');

    const again = path.join(lab.root, 'linux lane again');
    fs.cpSync(folders.linux, again, { recursive: true });
    const twice = await checkIn(lab, [folders.linux, again, folders.windows]);
    expect(twice.status).not.toBe(0);
    expect(twice.stdout).toContain('x86_64-unknown-linux-gnu aac-agent comes back 2 times:');
    expect(twice.stdout).toContain(folders.linux);
    expect(twice.stdout).toContain(again);
    expect(twice.stdout).toContain('x86_64-unknown-linux-gnu aac-cursor-account comes back 2 times:');
    expect(twice.stdout).toContain('x86_64-unknown-linux-gnu aac-usage-scan comes back 2 times:');

    const same = await checkIn(lab, [folders.windows, folders.windows, folders.linux, folders.mac]);
    expect(same.status).not.toBe(0);
    expect(same.stdout).toContain('x86_64-pc-windows-msvc aac-agent comes back 2 times:');
  });

  test('refuses a program that no folder holds, by name', async () => {
    const lab = makeLab();
    const folders = foldPerSystem(lab);
    fs.rmSync(path.join(folders.windows, WINDOWS.triple, 'usage'), { recursive: true });
    const done = await checkIn(lab, [folders.linux, folders.mac, folders.windows]);
    expect(done.status).not.toBe(0);
    expect(done.stdout).toContain('x86_64-pc-windows-msvc aac-usage-scan is missing: no folder holds it');
    expect(done.stdout).not.toContain('of the nine programs came back');
  });

  test('refuses a source note that names a kind without its hash', async () => {
    const lab = makeLab();
    const good = fs.readFileSync(lab.source, 'utf8');
    const cases: Array<[string, string]> = [
      ['a1b2c3d4e5 agent\n', 'does not read'],
      ['a1b2c3d4e5 agent 4b94eed6\n', 'is not 16 hex digits or more'],
      ['a1b2c3d4e5 agent 4b94eed67ea4e123\na1b2c3d4e5 agent 45b17f2658d90728\na1b2c3d4e5 usage 139ed6e01f74e786\n', 'names agent twice'],
      ['a1b2c3d4e5 agent 4b94eed67ea4e123\na1b2c3d4e5 cursor 45b17f2658d90728\na1b2c3d4e5 usage 139ed6e01f74e786\na1b2c3d4e5 tray 139ed6e01f74e786\n', "names 'tray'"],
      ['a1b2c3d4e5 agent 4b94eed67ea4e123\na1b2c3d4e5 cursor 45b17f2658d90728\n', 'the note holds 2 lines'],
      [
        'a1b2c3d4e5 agent 4b94eed67ea4e123\na1b2c3d4e5 cursor 45b17f2658d90728\na1b2c3d4e5 usage 0000000000000000\n',
        'was built from',
      ],
    ];
    for (const [written, said] of cases) {
      fs.writeFileSync(lab.source, written);
      const done = await check(lab);
      expect(done.status).not.toBe(0);
      expect(`${done.stdout}${done.stderr}`).toContain(said);
    }
    fs.writeFileSync(lab.source, good);
    const neighbour = await check(lab, false);
    expect(neighbour.stdout).toContain('RELEASE_PROGRAMS_CHECK_OK nine programs');
  });

  test('refuses a file that is not part of a delivery, by name', async () => {
    const lab = makeLab();
    const stray = path.join(lab.got, WINDOWS.triple, 'agent', 'aac-agent.old');
    fs.writeFileSync(stray, 'older');
    const done = await check(lab);
    expect(done.status).not.toBe(0);
    expect(done.stdout).toContain(`${stray} is not part of a delivery`);
    fs.rmSync(stray);

    const ledger = path.join(lab.got, 'SHA256SUMS.bak');
    fs.writeFileSync(ledger, 'older');
    const top = await check(lab);
    expect(top.status).not.toBe(0);
    expect(top.stdout).toContain(`${ledger} is not part of a delivery`);
    fs.rmSync(ledger);

    const neighbour = await check(lab, false);
    expect(neighbour.stdout).toContain('RELEASE_PROGRAMS_CHECK_OK nine programs');
  });

  test('refuses a fourth target, and a codesign line outside the Mac folder', async () => {
    const lab = makeLab();
    const fourth = path.join(lab.got, 'aarch64-pc-windows-msvc', 'agent');
    fs.mkdirSync(fourth, { recursive: true });
    fs.writeFileSync(path.join(fourth, 'aac-agent'), 'somewhere else');
    const done = await check(lab);
    expect(done.status).not.toBe(0);
    expect(done.stdout).toContain(`${path.join(lab.got, 'aarch64-pc-windows-msvc')} is not part of a delivery`);
    fs.rmSync(path.join(lab.got, 'aarch64-pc-windows-msvc'), { recursive: true });

    const line = path.join(lab.got, LINUX.triple, 'codesign.txt');
    fs.writeFileSync(line, '');
    const elsewhere = await check(lab);
    expect(elsewhere.status).not.toBe(0);
    expect(elsewhere.stdout).toContain(`${line} is not part of a delivery: only the Mac folder`);
    fs.rmSync(line);

    const neighbour = await check(lab, false);
    expect(neighbour.stdout).toContain('RELEASE_PROGRAMS_CHECK_OK nine programs');
  });

  test('refuses a link in place of a program', async () => {
    const lab = makeLab();
    const file = path.join(lab.got, LINUX.triple, 'usage', 'aac-usage-scan');
    const bytes = fs.readFileSync(file);
    const elsewhere = path.join(lab.root, 'aac-usage-scan');
    fs.writeFileSync(elsewhere, bytes, { mode: 0o755 });
    sidecar(lab, elsewhere, { glibc: '2.34' });
    fs.rmSync(file);
    fs.symlinkSync(elsewhere, file);
    const done = await check(lab);
    expect(done.status).not.toBe(0);
    expect(done.stdout).toContain(`${file} is a link, not a file`);
    fs.rmSync(file);
    fs.writeFileSync(file, bytes, { mode: 0o755 });
    sidecar(lab, file, { glibc: '2.34' });
    const neighbour = await check(lab, false);
    expect(neighbour.stdout).toContain('RELEASE_PROGRAMS_CHECK_OK nine programs');
  });

  test('asks agenthash.py of this repository for the commit instead of a note made by hand', async () => {
    const asked = await runChecked('python3', [agenthash, repoRoot, 'HEAD'], {
      env: { PATH: process.env.PATH ?? '' },
    });
    const sources = Object.fromEntries(
      asked.stdout
        .trim()
        .split('\n')
        .map((line) => {
          const [, kind, digest] = line.split(' ');
          return [kind, digest];
        })
    ) as Sources;
    expect(sources.agent).toHaveLength(16);

    const lab = makeLab(sources);
    const done = await checkCommit(lab, 'HEAD', [], false);
    expect(done.stdout).toContain('RELEASE_PROGRAMS_CHECK_OK nine programs');

    const handMade = await checkCommit(makeLab(), 'HEAD');
    expect(handMade.status).not.toBe(0);
    expect(handMade.stdout).toContain('was built from');

    const both = await checkCommit(lab, 'HEAD', ['--source', lab.source]);
    expect(both.status).toBe(2);
    expect(`${both.stdout}${both.stderr}`).toContain('give either --source or --commit, not both');

    const lost = await checkCommit(lab, '0000000000000000000000000000000000000000');
    expect(lost.status).toBe(2);
    expect(`${lost.stdout}${lost.stderr}`).toContain('agenthash.py cannot read 0000000000000000000000000000000000000000 here');
  });
});
