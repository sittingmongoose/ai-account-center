/** Deterministic coverage map. Heuristic kind labels are conservative, not coverage claims. */
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import assert from 'node:assert/strict';
const root = path.resolve(fileURLToPath(new URL('../..', import.meta.url)));
// The map is Git's own file list: an owned build copy or a tarball has no answer here, so name
// the requirement instead of failing inside execFileSync with the bare "Command failed" (row T8).
function needsCheckout(why) {
  console.error(`inventory: needs a Git checkout at ${root}: ${why}`);
  process.exit(1);
}
/** Whether two folders are the same one, by their real paths (a temporary folder is a symlink on macOS). */
function sameFolder(one, other) {
  const real = (dir) => {
    try {
      return fs.realpathSync.native(dir);
    } catch {
      return path.resolve(dir);
    }
  };
  return real(one) === real(other);
}
function firstLine(error) {
  return (
    String(error?.stderr ?? '').trim().split('\n')[0] ||
    String(error?.message ?? error).split('\n')[0]
  );
}
let tracked;
try {
  const top = execFileSync(
    'git',
    ['-c', `safe.directory=${root}`, 'rev-parse', '--show-toplevel'],
    { cwd: root, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] }
  ).trim();
  // Git answers for the whole repository it finds, not for this folder. An ignored build copy inside
  // another checkout finds that checkout's top, whose file list holds nothing under the copy: the map
  // would come out empty and validate. Only the top of a checkout can answer for its own files.
  if (!sameFolder(top, root)) needsCheckout(`Git's top level is ${top}`);
  tracked = execFileSync(
    'git',
    ['-c', `safe.directory=${root}`, 'ls-files', '--cached', '--others', '--exclude-standard', '-z'],
    { cwd: root, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] }
  )
    .split('\0')
    .filter(Boolean);
} catch (error) {
  needsCheckout(firstLine(error));
}
const rows = [];
for (const file of [...new Set(tracked)].sort()) {
  if (
    file.startsWith('node_modules') ||
    !fs.statSync(path.join(root, file), { throwIfNoEntry: false })?.isFile()
  )
    continue;
  const isTest =
    /(?:\.(?:test|spec)\.[cm]?[jt]s|(?:_test|test_)\w*\.py|Tests?\.swift|Tests?\.cs)$/.test(file) ||
    (/\.rs$/.test(file) &&
      /#\[\s*(?:tokio::test(?:\s*\([^)]*\))?|test)\s*\]/.test(fs.readFileSync(path.join(root, file), 'utf8'))) ||
    (file.startsWith('web-dashboard/tests/browser/') && file.endsWith('.check.mjs'));
  if (!isTest) continue;
  const source = fs.readFileSync(path.join(root, file), 'utf8');
  const evidence = [];
  if (
    /auth|session|origin|confirm|auto-switch|identity|reset.claim|guard|trusted|rate.limit/i.test(
      file
    )
  )
    evidence.push('safety');
  if (
    /\.listen\(|startServer\(|createServer\(|supertest|fetch\(|browser-check (run|audit|diff|report)|\.goto\(/.test(source)
  )
    evidence.push('HTTP');
  if (
    /\.py$/.test(file) ||
    /python3|pythonHelper|runPython|Bun\.spawn|spawnSync|execFileSync/.test(source)
  )
    evidence.push('helper');
  if (/\.each\(|testCases|cases\.json|vectors\.json/.test(source)) evidence.push('table');
  const kind = evidence[0] ?? 'internal';
  rows.push({
    file,
    kind,
    evidence,
    ...(kind === 'internal' ? { behaviourTest: 'uncovered' } : {}),
  });
}
const file = path.join(root, 'tests/spec/test-inventory.json');
const bytes =
  JSON.stringify(
    {
      schemaVersion: 1,
      policy:
        'Priority: safety, HTTP, helper, table, internal. Static classification only; internal mappings deliberately say uncovered until proven by a behaviour test.',
      tests: rows,
    },
    null,
    2
  ) + '\n';
if (process.argv.includes('--regenerate')) fs.writeFileSync(file, bytes);
else
  assert.equal(fs.readFileSync(file, 'utf8'), bytes, 'Test inventory drift; regenerate and review');
console.log(`${rows.length} test files inventoried`);
