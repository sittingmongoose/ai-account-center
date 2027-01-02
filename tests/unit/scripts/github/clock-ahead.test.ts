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

function footing() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-clock-ahead-footing-'));
  labs.push(dir);
  const calls = path.join(dir, 'calls');
  const stand = (name: string, body: string) => {
    const file = path.join(dir, name);
    fs.writeFileSync(
      file,
      `#!/usr/bin/env bash\nprintf '%s %s\\n' ${JSON.stringify(name)} "$*" >> ${JSON.stringify(calls)}\n${body}\n`
    );
    fs.chmodSync(file, 0o755);
  };
  stand('sudo', 'exit 0');
  stand('timedatectl', 'echo yes');
  stand('systemctl', 'exit 0');
  stand('date', '[ "${1:-}" = "-u" ] && [ "${2:-}" = "-s" ] && exit 0\nexec /usr/bin/date "$@"');
  return {
    dir,
    env: (extra: Record<string, string> = {}) => ({
      ...process.env,
      PATH: `${dir}:${process.env.PATH ?? ''}`,
      ...extra,
    }),
    calls: () => (fs.existsSync(calls) ? fs.readFileSync(calls, 'utf8') : ''),
  };
}

async function ask(tree: string, report: string, allowFailure = false) {
  return runChecked(tool, ['--part', 'pages', '--tree', tree, '--report', report], {
    cwd: repoRoot,
    allowFailure,
    env: footing().env(),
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

test('a test that is red today is named as one the clock could not be asked about', async () => {
  const { root, report } = lab({ 'a fixture that ends in ten days': -3, 'a fixture far away': 400 });
  const run = await ask(root, report);
  expect(run.status, run.detail).toBe(0);
  const found = answer(report);
  expect(found.named).toEqual([]);
  expect(found.couldNotAsk).toEqual(['js-pages: a fixture that ends in ten days']);
  expect(found.programs['js-pages'].couldNotAsk).toEqual(['a fixture that ends in ten days']);
  expect(found.asked).toBe(2);
  expect(run.stdout).toContain('CLOCK_AHEAD_NOT_ASKED js-pages: a fixture that ends in ten days');
  expect(run.stdout).toContain('asked 2 tests, 0 named, 1 could not be asked');
});

test('a tree whose tests all outlast the clock answers with no name', async () => {
  const { root, report } = lab({ 'a fixture far away': 400 });
  const run = await ask(root, report);
  expect(run.status, run.detail).toBe(0);
  expect(answer(report).named).toEqual([]);
});

test('a clock is refused before the first change unless a GitHub runner is asking', async () => {
  const { root, report } = lab({});
  const foot = footing();
  const run = await runChecked(tool, ['--part', 'js', '--tree', root, '--report', report], {
    cwd: repoRoot,
    allowFailure: true,
    env: foot.env({ GITHUB_ACTIONS: '', RUNNER_ENVIRONMENT: '' }),
  });
  expect(run.status, run.detail).toBe(2);
  expect(run.stderr).toContain('refusing to move this computer');
  expect(foot.calls(), 'sudo, timedatectl and date were never called').toBe('');
});

test('a shift puts the clock back after the command fails, and says so', async () => {
  const foot = footing();
  const run = await runChecked(tool, ['shift-run', '1', '--', 'bash', '-c', 'exit 3'], {
    cwd: repoRoot,
    allowFailure: true,
    env: foot.env({ GITHUB_ACTIONS: 'true', RUNNER_ENVIRONMENT: 'github-hosted' }),
  });
  expect(run.status).toBe(3);
  expect(foot.calls().match(/^sudo -n date -u -s /gm)?.length).toBe(2);
  expect(run.stdout).toContain('CLOCK_AHEAD_CLOCK back');
});

test('the js half on a runner asks test:fast through the clock shim, and its answer is read', async () => {
  const { root, report } = lab({});
  const foot = footing();
  const bun = path.join(foot.dir, 'bun');
  fs.writeFileSync(bun, '#!/usr/bin/env bash\nif [ "$1" = install ]; then exit 0; fi\necho "  1 pass"\necho "  0 fail"\n');
  fs.chmodSync(bun, 0o755);
  const run = await runChecked(tool, ['--part', 'js', '--days', '0', '--tree', root, '--report', report], {
    cwd: repoRoot,
    allowFailure: true,
    env: foot.env({ GITHUB_ACTIONS: 'true', RUNNER_ENVIRONMENT: 'github-hosted' }),
  });
  expect(run.status, run.detail).toBe(0);
  expect(answer(report).programs['js-fast'].ran).toBe(1);
  expect(foot.calls()).not.toContain('sudo ');
});

test('with no part given, every program is asked', async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-clock-ahead-'));
  labs.push(root);
  const foot = footing();
  const bun = path.join(foot.dir, 'bun');
  fs.writeFileSync(bun, '#!/usr/bin/env bash\nif [ "$1" = install ]; then exit 0; fi\necho "  1 pass"\necho "  0 fail"\n');
  fs.chmodSync(bun, 0o755);
  const run = await runChecked(tool, ['--days', '0', '--tree', root, '--report', path.join(root, 'answer.json')], {
    cwd: repoRoot,
    allowFailure: true,
    env: foot.env({ GITHUB_ACTIONS: 'true', RUNNER_ENVIRONMENT: 'github-hosted' }),
  });
  expect(run.status, run.detail).toBe(0);
  const asked = Object.keys(answer(path.join(root, 'answer.json')).programs).sort();
  expect(asked).toEqual(['js-fast', 'js-pages', 'rust-scanner', 'rust-workspace']);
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
