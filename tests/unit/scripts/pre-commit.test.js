const { expect, test } = require('bun:test');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const hook = path.resolve(__dirname, '../../../.husky/pre-commit');
const phases = ['ui:validate'];

// Run the real hook with harmless disposable command stand-ins. No git or
// product command executes; a failed phase must stop the hook's control flow.
function runHook({ failedPhase = '', env = {}, builtUi = true, host = 'build-host' } = {}) {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-hook-fixture-'));
  try {
    fs.writeFileSync(path.join(directory, 'bun'),
      '#!/bin/sh\nprintf "%s\\n" "$2" >> "$AAC_HOOK_FIXTURE_LOG"\n' +
      'if [ "$2" = "$AAC_HOOK_FIXTURE_FAIL" ]; then exit 17; fi\n', {mode: 0o700});
    fs.writeFileSync(path.join(directory, 'git'),
      '#!/bin/sh\nprintf "%s\\n" "web-dashboard/leptos/src/lib.rs"\n', {mode: 0o700});
    fs.writeFileSync(path.join(directory, 'hostname'),
      `#!/bin/sh\nprintf "%s\\n" "${host}"\n`, {mode: 0o700});
    if (builtUi) fs.mkdirSync(path.join(directory, 'dist', 'ui'), {recursive: true});
    const log = path.join(directory, 'phases');
    const result = spawnSync('/bin/sh', ['-e', hook], {
      cwd: directory,
      env: {PATH: directory + ':/usr/bin:/bin', AAC_HOOK_FIXTURE_LOG: log,
        AAC_HOOK_FIXTURE_FAIL: failedPhase, AAC_NO_LOCAL_RUST_BUILD: '', ...env},
      encoding: 'utf8', timeout: 5000,
    });
    const logged = fs.existsSync(log) ? fs.readFileSync(log, 'utf8').trim() : '';
    return {status: result.status, error: result.error, output: `${result.stdout}${result.stderr}`,
      phases: logged ? logged.split('\n') : []};
  } finally {
    fs.rmSync(directory, {recursive: true, force: true});
  }
}

for (const [index, phase] of phases.entries()) {
  test.skipIf(process.platform === 'win32')(`pre-commit stops after ${phase} fails`, () => {
    const result = runHook({failedPhase: phase});
    expect(result.error).toBeUndefined();
    expect(result.status).toBe(17);
    expect(result.phases).toEqual(phases.slice(0, index + 1));
  });
}
test.skipIf(process.platform === 'win32')('pre-commit accepts successful source and UI checks', () => {
  const result = runHook();
  expect(result.error).toBeUndefined();
  expect(result.status).toBe(0);
  expect(result.phases).toEqual(phases);
});

// A commit on a machine that must not build Rust never starts `cargo run` (TOOL-ISSUES
// husky-hook-vm: three lanes had a plain git commit start a cargo build on the VM).
test.skipIf(process.platform === 'win32')('pre-commit never builds on a machine that opts out of local Rust', () => {
  const result = runHook({env: {AAC_NO_LOCAL_RUST_BUILD: '1'}});
  expect(result.error).toBeUndefined();
  expect(result.status).toBe(0);
  expect(result.phases).toEqual([]);
  expect(result.output).toContain('NOT CHECKED');
  expect(result.output).toContain('AAC_NO_LOCAL_RUST_BUILD');
});

test.skipIf(process.platform === 'win32')('pre-commit never builds on the landing VM', () => {
  const result = runHook({host: 'ubuntuserver'});
  expect(result.error).toBeUndefined();
  expect(result.status).toBe(0);
  expect(result.phases).toEqual([]);
  expect(result.output).toContain('ubuntuserver');
});

test.skipIf(process.platform === 'win32')('pre-commit warns instead of building when the checkout has no dist/ui', () => {
  const result = runHook({builtUi: false});
  expect(result.error).toBeUndefined();
  expect(result.status).toBe(0);
  expect(result.phases).toEqual([]);
  expect(result.output).toContain('dist/ui');
});
