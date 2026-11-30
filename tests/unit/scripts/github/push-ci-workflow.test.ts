import { describe, expect, test } from 'bun:test';
import { spawnSync } from 'node:child_process';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';

function resolvePath(relativePath: string) {
  return path.resolve(import.meta.dir, relativePath);
}

/**
 * The `run:` script of one named step, dedented. The step decides the fast bucket's result in bash, so the test that
 * guards that decision runs the step's own script instead of matching its text.
 */
function stepScript(workflow: string, name: string): string {
  const lines = workflow.split('\n');
  const start = lines.findIndex((line) => line === `      - name: ${name}`);
  if (start === -1) throw new Error(`the workflow has no step named ${name}`);
  const block: string[] = [];
  for (const line of lines.slice(start + 1)) {
    // A line at or left of the step's own indentation starts the next step or the next job key.
    if (/^ {0,6}\S/.test(line)) break;
    block.push(line);
  }
  const runAt = block.findIndex((line) => /^\s+run: \|\s*$/.test(line));
  if (runAt === -1) throw new Error(`the step ${name} has no run block`);
  const indent = block[runAt].length - block[runAt].trimStart().length;
  return block
    .slice(runAt + 1)
    .map((line) => (line.trim() === '' ? '' : line.slice(indent + 2)))
    .join('\n');
}

/**
 * Run that script under bash with a fixed clock and a fixed test outcome. Nothing sleeps and no test command runs:
 * `date +%s` answers twice (the start, then the start plus the elapsed time) and `bun` exits with the given status, so
 * the step's own comparison and exit code are what the test observes.
 */
function runFastBucketStep(
  script: string,
  options: { elapsedSeconds: number; testStatus: number; budget: number; ceiling: number }
) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-fast-bucket-'));
  const bin = path.join(dir, 'bin');
  fs.mkdirSync(bin);
  const calls = path.join(dir, 'date-calls');
  const start = 1_700_000_000;
  fs.writeFileSync(
    path.join(bin, 'date'),
    [
      '#!/bin/sh',
      `calls=$(cat '${calls}' 2>/dev/null || echo 0)`,
      `echo $((calls + 1)) > '${calls}'`,
      `if [ "$calls" -lt 1 ]; then echo ${start}; else echo $(( ${start} + ${options.elapsedSeconds} )); fi`,
      '',
    ].join('\n'),
    { mode: 0o755 }
  );
  fs.writeFileSync(
    path.join(bin, 'bun'),
    `#!/bin/sh\necho "bun $*"\nexit ${options.testStatus}\n`,
    { mode: 0o755 }
  );
  const summary = path.join(dir, 'step-summary.md');
  const result = spawnSync('bash', ['-c', script], {
    cwd: dir,
    encoding: 'utf8',
    env: {
      ...process.env,
      PATH: `${bin}${path.delimiter}${process.env.PATH ?? ''}`,
      FAST_TEST_BUDGET_SECONDS: String(options.budget),
      FAST_TEST_CEILING_SECONDS: String(options.ceiling),
      GITHUB_STEP_SUMMARY: summary,
    },
  });
  const timing = path.join(dir, 'fast-bucket.json');
  return {
    exitCode: result.status,
    output: `${result.stdout ?? ''}${result.stderr ?? ''}`,
    summary: fs.existsSync(summary) ? fs.readFileSync(summary, 'utf8') : '',
    timing: fs.existsSync(timing) ? JSON.parse(fs.readFileSync(timing, 'utf8')) : null,
  };
}

/** The step runs bash arithmetic, so it needs bash; the Windows checkout that lacks it skips this case. */
const bashAvailable = spawnSync('bash', ['-c', 'exit 0']).status === 0;

describe('push ci workflow', () => {
  test('validates pushed branches without publishing a release', () => {
    const workflowPath = resolvePath('../../../../.github/workflows/push-ci.yml');

    expect(fs.existsSync(workflowPath)).toBe(true);

    const workflow = fs.readFileSync(workflowPath, 'utf8');

    expect(workflow).toContain('name: Push CI');
    expect(workflow).toContain('push:');
    expect(workflow).not.toMatch(/^\s+branches:/m);
    expect(workflow).toContain('group: push-ci-${{ github.ref }}');
    expect(workflow).toContain('cancel-in-progress: true');
    expect(workflow).toContain('runs-on: ubuntu-latest');
    expect(workflow).not.toContain('self-hosted');
    expect(workflow).toContain(
      "key: ${{ runner.os }}-bun-cache-v3-${{ hashFiles('bun.lock', 'web-dashboard/Cargo.lock') }}"
    );
    expect(workflow).not.toContain('ui/bun.lock');
    expect(workflow).not.toContain('restore-keys:');
    expect(workflow).toContain('name: ${{ matrix.check.name }}');
    // No TypeScript production source remains, so no typecheck, lint or format step.
    expect(workflow).not.toContain('bun run typecheck');
    expect(workflow).not.toContain('bun run lint');
    expect(workflow).not.toContain('bun run format:check');
    expect(workflow).toContain("cmd: 'cargo run --locked -p aac-xtask -- check personal'");
    expect(workflow).toContain("cmd: 'cargo run --locked -p aac-xtask -- check inventory'");
    // Every job installs straight from the lockfile: there is no dependency wrapper script.
    expect(workflow).not.toContain('scripts/ensure-deps.sh');
    expect(workflow.split('run: bun install --frozen-lockfile').length - 1).toBe(4);
    // The whole Rust workspace is tested on every push, from the lockfile.
    expect(workflow).toContain('name: rust-tests');
    expect(workflow).toContain('run: cargo test --workspace --locked');
    expect(workflow).toContain('run: bun run build:all');
    expect(workflow).toContain("FAST_TEST_BUDGET_SECONDS: '90'");
    expect(workflow).toContain('name: Test fast bucket with perf budget');
    expect(workflow).toContain('bun run test:fast');
    expect(workflow).toContain('test_status=$?');
    expect(workflow).toContain('exit "$test_status"');
    expect(workflow).toContain('::warning::test:fast took ${elapsed_seconds}s');
    expect(workflow).toContain('scripts/run-test-bucket.js');
    expect(workflow).toContain('run: bun run test:slow');
    // The retained Qwen bridge collector and its fixture are deleted, so no job runs Python.
    expect(workflow).not.toContain('name: Test offline Qwen plan collector');
    expect(workflow).not.toContain('plan_usage_test.py');
    expect(workflow).not.toContain('CCS_E2E_SKIP_BUILD');
    expect(workflow).not.toContain('test:e2e');
    expect(workflow).not.toMatch(
      /npm publish|semantic-release|gh release|docker\/build-push-action/
    );
  });

  test.skipIf(!bashAvailable)(
    'fails the fast bucket past its ceiling and keeps the elapsed seconds',
    () => {
      const workflow = fs.readFileSync(
        resolvePath('../../../../.github/workflows/push-ci.yml'),
        'utf8'
      );
      // Over the budget warns; over the ceiling fails. A bucket five times over budget stayed green
      // (TEST-AUDIT U-3), so these are the pinned values the run below exercises.
      const budget = Number(workflow.match(/FAST_TEST_BUDGET_SECONDS: '(\d+)'/)?.[1]);
      const ceiling = Number(workflow.match(/FAST_TEST_CEILING_SECONDS: '(\d+)'/)?.[1]);
      expect([budget, ceiling]).toEqual([90, 180]);
      const script = stepScript(workflow, 'Test fast bucket with perf budget');

      // A successful command above the ceiling fails, with the numbers the step wrote down.
      const over = runFastBucketStep(script, {
        elapsedSeconds: 450,
        testStatus: 0,
        budget,
        ceiling,
      });
      expect(over.exitCode).toBe(1);
      expect(over.summary).toContain('Elapsed: 450s');
      expect(over.summary).toContain('over the 180s ceiling');
      expect(over.summary).toContain('Ceiling: 180s (failure)');
      expect(over.output).toContain('::error::test:fast took 450s');
      expect(over.timing).toEqual({
        elapsedSeconds: 450,
        budgetSeconds: 90,
        ceilingSeconds: 180,
        testStatus: 0,
      });

      // Between the budget and the ceiling it passes, and says which line was crossed.
      const warning = runFastBucketStep(script, {
        elapsedSeconds: 120,
        testStatus: 0,
        budget,
        ceiling,
      });
      expect(warning.exitCode).toBe(0);
      expect(warning.summary).toContain('over the 90s budget, under the 180s ceiling');
      expect(warning.output).toContain('::warning::test:fast took 120s');
      expect(warning.timing?.elapsedSeconds).toBe(120);

      // At the ceiling exactly it still passes: only a longer bucket fails.
      const atCeiling = runFastBucketStep(script, {
        elapsedSeconds: 180,
        testStatus: 0,
        budget,
        ceiling,
      });
      expect(atCeiling.exitCode).toBe(0);

      // Within budget, a successful command passes.
      const within = runFastBucketStep(script, {
        elapsedSeconds: 20,
        testStatus: 0,
        budget,
        ceiling,
      });
      expect(within.exitCode).toBe(0);
      expect(within.summary).toContain('within budget');
      expect(within.output).not.toContain('::error::');

      // A red bucket fails with its own code, whatever the clock says.
      const red = runFastBucketStep(script, {
        elapsedSeconds: 20,
        testStatus: 3,
        budget,
        ceiling,
      });
      expect(red.exitCode).toBe(3);
      expect(red.timing?.testStatus).toBe(3);

      // The run keeps the file the step wrote.
      expect(workflow).toContain('name: fast-bucket-timing');
      expect(workflow).toContain('if-no-files-found: warn');
      // The ceiling sits above the budget, so the budget keeps warning instead of failing.
      expect(ceiling).toBeGreaterThan(budget);
    }
  );

  test('ships the Linux history store and status readers the spec suite needs', () => {
    const workflow = fs.readFileSync(
      resolvePath('../../../../.github/workflows/push-ci.yml'),
      'utf8'
    );
    const build = workflow.indexOf('run: bun run build:all');
    const natives = workflow.indexOf('bun run store:build\n          bun run status:build');
    const upload = workflow.indexOf('name: Upload dist artifact');
    // tests/spec/read-http-parity.ts refuses a stub store; the modules must be in dist/ before upload.
    expect(build).toBeGreaterThan(-1);
    expect(natives).toBeGreaterThan(build);
    expect(upload).toBeGreaterThan(natives);
  });

  test('keeps the in-checkout Bun cache out of every git-listed scan', () => {
    const workflow = fs.readFileSync(
      resolvePath('../../../../.github/workflows/push-ci.yml'),
      'utf8'
    );
    const ignore = fs.readFileSync(resolvePath('../../../../.gitignore'), 'utf8');
    // CI keeps BUN_INSTALL_CACHE_DIR inside the checkout; untracked scans (tests/spec/inventory.mjs
    // uses `git ls-files --others --exclude-standard`) must not see the cached packages' tests.
    expect(workflow).toContain('BUN_INSTALL_CACHE_DIR: ${{ github.workspace }}/.bun/install/cache');
    expect(ignore).toMatch(/^\.bun\/$/m);
  });
});
