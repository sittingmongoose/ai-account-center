import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { createRequire } from 'node:module';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const guard = require('../../scripts/personal-detail-guard.js');

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const POLICY = path.join(ROOT, 'crates/aac-xtask/src/guard-policy.json');
const PROFILES = [
  'crates/aac-agent/src/rollback.rs',
  'crates/aac-agent/tests/agent.rs',
  'crates/aac-http/src/public_auth/native_owners/login_delivery.rs',
  'crates/aac-http/src/signins/step3_static.rs',
  'crates/aac-snapshot/tests/parity.rs',
  'crates/aac-snapshot/tests/reader.rs',
  'crates/aac-views/src/logins.rs',
  'docs/codex-auth.md',
  'web-dashboard/tests/browser/checks/claude-signins.check.mjs',
];
const RETIRED_HASH = '4cbf3bb7cc33b9c3e9ccd3cfd9c29cfd423aab010f86516a93dd8a074ffe8098';
const ONLY_RETIRED = { words: new Set([RETIRED_HASH]), ipv4: new Set() };

function git(args, cwd = ROOT) {
  return execFileSync('git', args, { cwd, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 });
}

function retiredLine(text) {
  const hit = guard.scanText(text, ONLY_RETIRED).find(({ kind }) => kind === 'word');
  return hit ? text.split('\n')[hit.line - 1] : null;
}

function historicLine(file) {
  const commits = git(['log', '--format=%H', '-n', '20', '--', file])
    .trim()
    .split('\n')
    .filter(Boolean);
  for (const commit of commits) {
    const line = retiredLine(git(['show', `${commit}:${file}`]));
    if (line) return line;
  }
  return null;
}

test('both guard copies block the retired profile name', () => {
  assert.ok(guard.blockedWords.has(RETIRED_HASH), 'the pre-push guard must block it');
  const policy = JSON.parse(fs.readFileSync(POLICY, 'utf8'));
  assert.ok(policy.words.includes(RETIRED_HASH), 'the Rust guard must block it');
});

test('no tracked file still holds the retired profile name', () => {
  for (const file of PROFILES) {
    assert.equal(retiredLine(fs.readFileSync(path.join(ROOT, file), 'utf8')), null, file);
  }
});

test('a file holding the retired profile name fails the guard', (t) => {
  if (git(['rev-parse', '--is-shallow-repository']).trim() === 'true') {
    return t.skip('a shallow clone has no commit that held the retired profile name');
  }
  const file = PROFILES[0];
  const line = historicLine(file);
  assert.ok(line, `no commit of ${file} holds the retired profile name`);
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-personal-guard-'));
  try {
    fs.mkdirSync(path.dirname(path.join(root, file)), { recursive: true });
    fs.writeFileSync(path.join(root, file), `${line}\n`);
    git(['init', '-q'], root);
    git(['add', '--', file], root);
    assert.deepEqual(
      guard.scanRepository(root).map(({ file: reported }) => reported),
      [file]
    );
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});
