import { afterEach, expect, setDefaultTimeout, test } from 'bun:test';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import { TEST_TIMEOUT_MS, installProcessGroupCleanup, runChecked } from './bounded-subprocess';

const repoRoot = path.resolve(import.meta.dir, '../../../..');
const tool = path.join(repoRoot, 'scripts/github/clock-ahead');
const DAY = 86_400_000;

const labs: string[] = [];
setDefaultTimeout(TEST_TIMEOUT_MS);
installProcessGroupCleanup();
afterEach(() => {
  for (const root of labs.splice(0)) fs.rmSync(root, { recursive: true, force: true });
});

const stamp = (days: number) => new Date(Date.now() + days * DAY).toISOString();

function lab(fixtures: Record<string, number>) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-clock-ahead-'));
  labs.push(root);
  const tests = path.join(root, 'web-dashboard/tests');
  fs.mkdirSync(tests, { recursive: true });
  for (const [name, endsInDays] of Object.entries(fixtures)) {
    fs.writeFileSync(
      path.join(tests, `${name}.test.mjs`),
      [
        "import assert from 'node:assert/strict';",
        "import { test } from 'node:test';",
        `const ends = Date.parse('${stamp(endsInDays)}');`,
        `test('${name}', () => {`,
        '  assert.ok(Date.now() < ends);',
        '});',
        '',
      ].join('\n')
    );
  }
  return { root, report: path.join(root, 'answer.json') };
}

const answer = (report: string) => JSON.parse(fs.readFileSync(report, 'utf8'));

async function ask(tree: string, report: string, allowFailure = false) {
  return runChecked(tool, ['--part', 'pages', '--tree', tree, '--report', report], {
    cwd: repoRoot,
    allowFailure,
  });
}

test('a fixture that ends in ten days is named and a far one is not', async () => {
  const { root, report } = lab({ 'a fixture that ends in ten days': 10, 'a fixture far away': 400 });
  const run = await ask(root, report);
  expect(run.status, run.detail).toBe(0);
  const found = answer(report);
  expect(found.days).toBe(45);
  expect(found.named).toEqual(['js-pages: a fixture that ends in ten days']);
  expect(found.programs['js-pages'].redAhead).toBe(1);
  expect(found.programs['js-pages'].redToday).toBe(0);
  expect(run.stdout).toContain('AHEAD js-pages: a fixture that ends in ten days');
});

test('a test already red today is not named, because the clock is not why it is red', async () => {
  const { root, report } = lab({ 'a fixture that ends in ten days': -3 });
  const run = await ask(root, report);
  expect(run.status, run.detail).toBe(0);
  const found = answer(report);
  expect(found.named).toEqual([]);
  expect(found.programs['js-pages'].redAhead).toBe(1);
  expect(found.programs['js-pages'].redToday).toBe(1);
});

test('a tree whose tests all outlast the clock answers with no name', async () => {
  const { root, report } = lab({ 'a fixture far away': 400 });
  const run = await ask(root, report);
  expect(run.status, run.detail).toBe(0);
  expect(answer(report).named).toEqual([]);
});

test('a worker that is not a part of its suite is refused before anything runs', async () => {
  const run = await runChecked(tool, ['--part', 'pages', '--worker', '3/2'], { cwd: repoRoot, allowFailure: true });
  expect(run.status).toBe(2);
  expect(run.stderr).toContain('is not a part of 2 parts');
});

test('the workspace half asks the tests its neighbour asks, skipping the six that need the built dashboard', () => {
  const workflow = fs.readFileSync(path.join(repoRoot, '.github/workflows/push-ci.yml'), 'utf8');
  const start = workflow.indexOf('Test this part of the Rust workspace');
  const step = workflow.slice(start, workflow.indexOf('\n      - name:', start));
  const skipped = [...step.matchAll(/--skip (\w+)/g)].map((match) => match[1]);
  expect(skipped.length).toBeGreaterThan(0);
  const script = fs.readFileSync(tool, 'utf8');
  for (const name of skipped) expect(script).toContain(`--skip ${name}`);
});

test('the answer is a report file the release keeps, never a red run', async () => {
  const { root, report } = lab({ 'a fixture that ends in ten days': 10 });
  const run = await ask(root, report);
  expect(run.status).toBe(0);
  expect(fs.existsSync(report)).toBe(true);
  expect(answer(report).tree).toBe(root);
  expect(answer(report).part).toBe('pages');
});
