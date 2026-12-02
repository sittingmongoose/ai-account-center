const { expect, test } = require('bun:test');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const gate = path.resolve(__dirname, '../../../scripts/ci-parity-gate.sh');

// Run the real gate with stub git/hostname/bun. The gate cd's to its own repo root,
// so the stubs live here and only answer the calls the early-exit branch makes:
// rev-parse, ls-remote/fetch, show-ref, merge-base, ls-files, diff. The M0 binary is
// theAAC_M0_NATIVE_BINARY fixture below; bun is a stub that records its call.
function runGate({ rustDiff = '', baseKnown = true, native = true, host = 'ubuntuserver' } = {}) {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-gate-fixture-'));
  try {
    fs.writeFileSync(path.join(directory, 'hostname'),
      `#!/bin/sh\nprintf "%s\\n" "${host}"\n`, { mode: 0o700 });
    fs.writeFileSync(path.join(directory, 'git'),
      '#!/bin/sh\n' +
      'printf "%s\\n" "$*" >> "$AAC_GATE_FIXTURE_LOG"\n' +
      'case "$*" in\n' +
      '  "rev-parse --abbrev-ref HEAD") printf "%s\\n" "tools63" ;;\n' +
      '  "ls-remote --exit-code --heads origin tools63") exit 0 ;;\n' +
      '  "fetch origin tools63 --quiet") exit 0 ;;\n' +
      '  "ls-files -- plans") exit 0 ;;\n' +
      '  "show-ref --verify --quiet refs/remotes/origin/tools63") ' + (baseKnown ? 'exit 0 ;;' : 'exit 1 ;;') + '\n' +
      '  "merge-base --is-ancestor origin/tools63 HEAD") exit 0 ;;\n' +
      `  "diff --name-only origin/tools63...HEAD -- crates/ Cargo.toml Cargo.lock") printf "%s" '${rustDiff}'; ;;\n` +
      '  *) exit 0 ;;\n' +
      'esac\n', { mode: 0o700 });
    fs.writeFileSync(path.join(directory, 'bun'),
      '#!/bin/sh\n' +
      'printf "AAC_RUST_PUBLIC_BINARY=%s args:%s\\n" "$AAC_RUST_PUBLIC_BINARY" "$*" >> "$AAC_GATE_FIXTURE_LOG"\n' +
      `printf "%s\\n" "bun $*" >> "$AAC_GATE_FIXTURE_LOG"\n` +
      'exit 0\n', { mode: 0o700 });
    let nativePath = path.join(directory, 'aac-http');
    if (native) {
      fs.writeFileSync(nativePath, '#!/bin/sh\n', { mode: 0o700 });
    } else {
      nativePath = path.join(directory, 'missing-native');
    }
    // The gate runs `node scripts/personal-detail-guard.js` before the early exit; link this
    // machine's real node into the fixture PATH (Nas1 keeps node outside /usr/bin, and the
    // test runner's own directory holds bun, not node) or every case dies with status 127.
    const nodeDir = (process.env.PATH || '').split(path.delimiter).find((dir) => {
      try {
        fs.accessSync(path.join(dir, 'node'), fs.constants.X_OK);
        return true;
      } catch {
        return false;
      }
    });
    if (nodeDir) fs.symlinkSync(path.join(nodeDir, 'node'), path.join(directory, 'node'));
    const log = path.join(directory, 'calls');
    const result = spawnSync(gate, [], {
      cwd: directory,
      env: {
        PATH: directory + ':/usr/bin:/bin',
        AAC_GATE_FIXTURE_LOG: log,
        AAC_M0_NATIVE_BINARY: nativePath,
        AAC_NO_LOCAL_RUST_BUILD: '',
      },
      encoding: 'utf8',
      timeout: 30000,
    });
    const calls = fs.existsSync(log) ? fs.readFileSync(log, 'utf8') : '';
    return { status: result.status, error: result.error, output: `${result.stdout}${result.stderr}`, calls };
  } finally {
    fs.rmSync(directory, { recursive: true, force: true });
  }
}

// Without the fix the early-exit branch never calls bun: these M0 assertions fail.
test.skipIf(process.platform === 'win32')('M0 runs against installed natives when the branch has no Rust change', () => {
  const result = runGate({});
  expect(result.error).toBeUndefined();
  expect(result.status).toBe(0);
  expect(result.calls).toContain('test tests/integration/web-server/m0-spec.test.ts');
  expect(result.calls).toContain('AAC_RUST_PUBLIC_BINARY=');
  expect(result.output).toContain('M0 passed against the installed natives');
});

test.skipIf(process.platform === 'win32')('M0 is named NOT CHECKED when the branch has a Rust change', () => {
  const result = runGate({ rustDiff: 'crates/aac-http/src/lib.rs\\n' });
  expect(result.error).toBeUndefined();
  expect(result.status).toBe(0);
  expect(result.calls).not.toContain('m0-spec.test.ts');
  expect(result.output).toContain('tray parity and public-contract replay');
  expect(result.output).toContain('NOT CHECKED');
  expect(result.output).toContain('stale');
});

test.skipIf(process.platform === 'win32')('M0 is named NOT CHECKED when no installed natives exist', () => {
  const result = runGate({ native: false });
  expect(result.error).toBeUndefined();
  expect(result.status).toBe(0);
  expect(result.calls).not.toContain('m0-spec.test.ts');
  expect(result.output).toContain('tray parity and public-contract replay');
  expect(result.output).toContain('NOT CHECKED');
  expect(result.output).toContain('no installed natives');
});

test.skipIf(process.platform === 'win32')('M0 is named NOT CHECKED when the base branch is unknown', () => {
  const result = runGate({ baseKnown: false });
  expect(result.error).toBeUndefined();
  expect(result.status).toBe(0);
  expect(result.calls).not.toContain('m0-spec.test.ts');
  expect(result.output).toContain('NOT CHECKED');
  expect(result.output).toContain('base branch is unknown');
});
