import { expect, test } from 'bun:test';
import { spawnSync, type SpawnSyncReturns } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import writeExecutable from '../../support/write-executable.cjs';

const root = path.resolve(import.meta.dir, '../../..');
const posixTest = process.platform === 'win32' ? test.skip : test;

function withFixture(
  check: (fixture: {
    run: (entry: string, env?: Record<string, string>) => SpawnSyncReturns<string>;
    calls: () => string[];
  }) => void
) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-parity-gate-'));
  const write = (file: string, body: string, mode = 0o600) => {
    const dest = path.join(dir, file);
    fs.mkdirSync(path.dirname(dest), { recursive: true });
    if (mode & 0o111) writeExecutable(dest, body, mode);
    else fs.writeFileSync(dest, body, { mode });
  };
  try {
    const { scripts } = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'));
    write(
      'package.json',
      JSON.stringify({
        scripts: {
          'validate:ci-parity': scripts['validate:ci-parity'],
          'test:fast': scripts['test:fast'],
          'test:slow': scripts['test:slow'],
          'build:all': 'mkdir -p dist && touch dist/build-info.json',
          'ui:validate': 'true',
        },
      })
    );
    write('web-dashboard/leptos/Cargo.toml', '');
    for (const script of ['ci-parity-gate.sh', 'test-bucket.mjs']) {
      write(`scripts/${script}`, fs.readFileSync(path.join(root, 'scripts', script), 'utf8'));
    }
    write('tests/spec/run.mjs', fs.readFileSync(path.join(root, 'tests/spec/run.mjs'), 'utf8'));
    for (const script of ['inventory.mjs', 'read-number-vectors.mjs']) {
      write(`tests/spec/${script}`, `import { appendFileSync } from 'node:fs'; appendFileSync('calls', '${script}\\n');`);
    }
    write('tests/spec/tables.test.ts', "import { test } from 'bun:test'; test('placeholder', () => {});");
    write('scripts/personal-detail-guard.js', "require('node:fs').appendFileSync('calls', 'personal guard\\n');");
    write('bin/git', '#!/bin/sh\n[ "$1" = rev-parse ] && printf "fixture\\n"\nexit 0\n', 0o700);
    write('bin/hostname', '#!/bin/sh\nprintf "fixture-host\\n"\n', 0o700);
    write('bin/python3', '#!/bin/sh\nexit 0\n', 0o700);
    write('bin/rustup', '#!/bin/sh\necho rustup >> calls\nexit 97\n', 0o700);
    write(
      'bin/cargo',
      `#!/bin/sh
if [ "$1" = run ]; then
  echo 'cargo personal' >> calls
  exit 0
fi
if [ "$1" = build ] && [ "$HOME" = "$PWD/caller-home" ] &&
   [ "\${CARGO_HOME:-}" = "$HOME/cargo" ] && [ "\${RUSTUP_HOME:-}" = "$HOME/rustup" ] &&
   [ "\${CARGO_TARGET_DIR:-}" = "$PWD/custom target" ]; then
  echo 'cargo outside the fixture' >> calls
  printf '{"reason":"compiler-artifact","target":{"name":"aac-xtask"},"executable":"%s"}\\n' "$CARGO_TARGET_DIR/debug/aac-xtask"
  exit 0
fi
echo cargo >> calls
exit 97
`,
      0o700
    );
    const prebuilt = `#!/bin/sh
set -eu
printf 'xtask %s %s\\n' "$1" "$2" >> calls
[ "$HOME" = "$CCS_HOME" ]
if [ "\${NODE_ENV:-}" = test ]; then
  [ "$HOME" != "$PWD/caller-home" ]
  [ -z "\${CARGO_HOME:-}\${RUSTUP_HOME:-}\${CARGO_TARGET_DIR:-}" ]
fi
`;
    write('bin/prebuilt xtask', prebuilt, 0o700);
    write('custom target/debug/aac-xtask', prebuilt, 0o700);
    fs.mkdirSync(path.join(dir, 'tmp'));
    fs.mkdirSync(path.join(dir, 'caller-home'));
    const env = {
      PATH: [path.join(dir, 'bin'), path.dirname(process.execPath), process.env.PATH].join(path.delimiter),
      HOME: path.join(dir, 'caller-home'),
      CCS_HOME: path.join(dir, 'caller-home'),
      CARGO_HOME: path.join(dir, 'caller-home', 'cargo'),
      RUSTUP_HOME: path.join(dir, 'caller-home', 'rustup'),
      CARGO_TARGET_DIR: path.join(dir, 'custom target'),
      TMPDIR: path.join(dir, 'tmp'),
      AAC_NO_LOCAL_RUST_BUILD: '1',
    };
    check({
      run: (entry, extra = {}) =>
        spawnSync(process.execPath, entry === 'spec' ? ['tests/spec/run.mjs'] : ['run', entry], {
          cwd: dir,
          env: { ...env, ...extra },
          encoding: 'utf8',
        }),
      calls: () =>
        fs.existsSync(path.join(dir, 'calls'))
          ? fs.readFileSync(path.join(dir, 'calls'), 'utf8').trim().split('\n')
          : [],
    });
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

posixTest('the pre-push gate runs its personal guard and explains why it skips buckets without a prebuilt runner', () => {
  withFixture(({ run, calls }) => {
    const result = run('validate:ci-parity');
    expect(calls()).toEqual(['personal guard']);
    expect(result.status).toBe(0);
    expect(result.stdout).toContain('no AAC_XTASK_BINARY');
  });
});

posixTest('the pre-push gate runs a supplied fast runner in the isolated home without Cargo or rustup', () => {
  withFixture(({ run, calls }) => {
    const result = run('validate:ci-parity', { AAC_XTASK_BINARY: 'bin/prebuilt xtask' });
    expect(calls()).toEqual(['personal guard', 'xtask test fast']);
    expect(result.status).toBe(0);
    expect(result.stdout).toContain('Skipping the slow bucket');
  });
});

posixTest('the fast package script never calls Cargo or rustup when local builds are disabled', () => {
  withFixture(({ run, calls }) => {
    const skipped = run('test:fast');
    expect(calls()).toEqual([]);
    expect(skipped.status).toBe(0);
    expect(skipped.stdout).toContain('no AAC_XTASK_BINARY');

    const prebuilt = run('test:fast', { AAC_XTASK_BINARY: 'bin/prebuilt xtask' });
    expect(calls()).toEqual(['xtask test fast']);
    expect(prebuilt.status).toBe(0);
  });
});

posixTest('the build host resolves the runner before clearing the fixture environment', () => {
  withFixture(({ run, calls }) => {
    const result = run('validate:ci-parity', {
      AAC_NO_LOCAL_RUST_BUILD: '0',
      AAC_STORE_RUST: 'off',
      AAC_STATUS_RUST: 'off',
      AAC_LEPTOS_RUST: 'off',
    });
    expect(calls()).toEqual([
      'personal guard',
      'cargo personal',
      'cargo outside the fixture',
      'xtask test fast',
      'xtask test slow',
    ]);
    expect(result.status).toBe(0);
  });
});

posixTest('the spec runner avoids Cargo on a no-build host and uses the supplied binary when present', () => {
  withFixture(({ run, calls }) => {
    const result = run('spec');
    expect(result.status).toBe(0);
    expect(result.stderr).toContain('One-file policy NOT CHECKED');
    expect(calls()).toEqual(['inventory.mjs', 'read-number-vectors.mjs']);

    const prebuilt = run('spec', { AAC_XTASK_BINARY: 'bin/prebuilt xtask' });
    expect(prebuilt.status).toBe(0);
    expect(prebuilt.stderr).not.toContain('One-file policy NOT CHECKED');
    expect(calls().slice(2)).toEqual([
      'inventory.mjs',
      'xtask check one-file-policy',
      'read-number-vectors.mjs',
    ]);
  });
});
