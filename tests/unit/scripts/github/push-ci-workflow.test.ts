import { describe, expect, test } from 'bun:test';
import { spawnSync } from 'node:child_process';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';

const repoRoot = path.resolve(import.meta.dir, '../../../..');
const trustedAuthorGate =
  'contains(fromJSON(\'["COLLABORATOR","MEMBER","OWNER"]\'), github.event.pull_request.author_association)';

type Step = {
  name?: string;
  uses?: string;
  run?: string;
  if?: string;
  with?: Record<string, unknown>;
  env?: Record<string, string>;
};
type Job = {
  if?: string;
  needs?: string[];
  'runs-on': string;
  'timeout-minutes'?: number;
  env?: Record<string, string>;
  steps: Step[];
};
type Workflow = {
  on: Record<string, unknown>;
  permissions?: Record<string, string>;
  concurrency?: { group: string; 'cancel-in-progress': string | boolean };
  jobs: Record<string, Job>;
};

const source = fs.readFileSync(path.join(repoRoot, '.github/workflows/push-ci.yml'), 'utf8');
const workflow = Bun.YAML.parse(source) as Workflow;
const jobs = workflow.jobs;
const sourceJobs = Object.entries(jobs).filter(([name]) => name !== 'ci-gate');

function commandsOf(job: Job): string {
  return job.steps.map((step) => step.run ?? '').join('\n');
}

function step(jobName: string, stepName: string): Step {
  const found = jobs[jobName].steps.find((candidate) => candidate.name === stepName);
  if (!found) throw new Error(`${jobName} has no step named ${stepName}`);
  return found;
}

function runGate(trusted: boolean, results: Record<string, string>) {
  const gate = step('ci-gate', 'Verify every applicable job succeeded');
  const resultList = String(gate.env!.RESULTS).replace(
    /\$\{\{\s*needs\.([\w-]+)\.result\s*\}\}/g,
    (_, name: string) => results[name] ?? 'missing'
  );
  return spawnSync('bash', ['-c', gate.run!], {
    env: { PATH: process.env.PATH ?? '', TRUSTED: String(trusted), RESULTS: resultList },
    encoding: 'utf8',
  });
}

function runFastBucket(options: { ceiling: string; bunExit: number }) {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-fast-bucket-'));
  try {
    const binDirectory = path.join(directory, 'bin');
    fs.mkdirSync(binDirectory);
    const stub = path.join(binDirectory, 'bun');
    fs.writeFileSync(stub, `#!/bin/sh\nexit ${options.bunExit}\n`, { mode: 0o755 });
    const result = spawnSync(
      'bash',
      ['-c', step('test', 'Test fast bucket with perf budget').run!],
      {
        cwd: directory,
        env: {
          PATH: `${binDirectory}:${process.env.PATH ?? ''}`,
          GITHUB_STEP_SUMMARY: path.join(directory, 'summary.md'),
          FAST_TEST_BUDGET_SECONDS: '90',
          FAST_TEST_CEILING_SECONDS: options.ceiling,
        },
        encoding: 'utf8',
      }
    );
    const timing = JSON.parse(fs.readFileSync(path.join(directory, 'fast-bucket.json'), 'utf8'));
    return { status: result.status, timing };
  } finally {
    fs.rmSync(directory, { recursive: true, force: true });
  }
}

describe('push ci workflow policy', () => {
  test('checks main pushes, pull requests and manual dispatch', () => {
    expect(Object.keys(workflow.on).sort()).toEqual(['pull_request', 'push', 'workflow_dispatch']);
    expect((workflow.on.push as { branches: string[] }).branches).toEqual(['main']);
    expect(workflow.concurrency!['cancel-in-progress']).toContain("refs/heads/main");
  });

  test('runs on hosted runners, reads only, and publishes nothing', () => {
    expect(source).not.toContain('self-hosted');
    expect(workflow.permissions).toEqual({ contents: 'read' });
    expect(source).not.toMatch(/^\s*[\w-]+:\s*write\s*$/m);
    expect(source).not.toMatch(
      /npm publish|semantic-release|gh release|docker\/build-push-action|action-gh-release/
    );
    for (const [name, job] of Object.entries(jobs)) {
      expect(job['runs-on'], `${name} runner`).toMatch(/^(ubuntu|windows)-latest$/);
    }
  });

  test('every job that runs Rust uses the pinned toolchain', () => {
    for (const [name, job] of sourceJobs) {
      if (!/\bcargo\b|bun run (build|store)/.test(commandsOf(job))) continue;
      const toolchains = job.steps.filter((candidate) =>
        candidate.uses?.startsWith('dtolnay/rust-toolchain@')
      );
      expect(toolchains.length, `${name} must set up the Rust toolchain`).toBeGreaterThan(0);
      for (const toolchain of toolchains) {
        expect(toolchain.with?.toolchain, `${name} toolchain`).toBe('1.99.1');
      }
    }
  });

  test('pull requests run source only for trusted authors, and checkouts keep no credentials', () => {
    for (const [name, job] of sourceJobs) {
      expect(job.if, `${name} must gate source execution`).toContain(trustedAuthorGate);
      expect(job.if, `${name} must still run on pushes`).toContain("github.event_name != 'pull_request'");
      for (const checkout of job.steps.filter((candidate) => candidate.uses?.startsWith('actions/checkout@'))) {
        expect(checkout.with?.['persist-credentials'], `${name} checkout`).toBe(false);
      }
    }
    expect(jobs['ci-gate'].if).toBe('always()');
    expect(jobs['ci-gate'].steps.some((candidate) => candidate.uses?.startsWith('actions/checkout@'))).toBe(false);
  });

  test('the gate needs every job and passes only when each reports success', () => {
    const names = sourceJobs.map(([name]) => name).sort();
    expect([...jobs['ci-gate'].needs!].sort()).toEqual(names);

    const allSuccess = Object.fromEntries(names.map((name) => [name, 'success']));
    expect(runGate(true, allSuccess).status).toBe(0);
    for (const outcome of ['skipped', 'failure', 'cancelled']) {
      const result = runGate(true, { ...allSuccess, [names[0]]: outcome });
      expect(result.status, `a trusted run with ${names[0]} ${outcome}`).toBe(1);
      expect(result.stdout).toContain(names[0]);
    }
    const allSkipped = Object.fromEntries(names.map((name) => [name, 'skipped']));
    expect(runGate(false, allSkipped).status, 'a reviewed-fork pull request').toBe(0);
  });

  test('a fast bucket over its ceiling fails the job and under it passes', () => {
    const over = runFastBucket({ ceiling: '-1', bunExit: 0 });
    expect(over.status).toBe(1);
    expect(over.timing.ceilingSeconds).toBe(-1);

    const within = runFastBucket({ ceiling: '180', bunExit: 0 });
    expect(within.status).toBe(0);

    const failed = runFastBucket({ ceiling: '180', bunExit: 3 });
    expect(failed.status).toBe(3);
    expect(failed.timing.testStatus).toBe(3);
  });

  test('the fast bucket runs a prebuilt test runner so compile time stays outside its timer', () => {
    const job = jobs.test;
    expect(job.env!.AAC_XTASK_BINARY).toContain('target/debug/aac-xtask');
    const names = job.steps.map((candidate) => candidate.name);
    expect(names.indexOf('Build the test runner outside the timer')).toBeGreaterThan(-1);
    expect(names.indexOf('Build the test runner outside the timer')).toBeLessThan(
      names.indexOf('Test fast bucket with perf budget')
    );
    expect(job.env!.FAST_TEST_BUDGET_SECONDS).toBe('90');
    expect(job.env!.FAST_TEST_CEILING_SECONDS).toBe('180');
  });

  test('the Rust workspace tests start with the build, and only packaged-build tests wait for it', () => {
    expect(jobs['rust-tests'].needs).toBeUndefined();
    expect(jobs['rust-dist-tests'].needs).toEqual(['build']);
    expect(jobs['rust-dist-tests'].steps.some((candidate) => candidate.uses?.startsWith('actions/download-artifact@'))).toBe(true);
    expect(jobs['rust-tests'].steps.some((candidate) => candidate.uses?.startsWith('actions/download-artifact@'))).toBe(false);
  });

  test('ships one dashboard build and no native modules', () => {
    const buildSteps = jobs.build.steps.map((candidate) => candidate.run ?? candidate.uses ?? '');
    const build = buildSteps.findIndex((entry) => entry.includes('bun run build:all'));
    const upload = buildSteps.findIndex((entry) => entry.startsWith('actions/upload-artifact@'));
    expect(build).toBeGreaterThan(-1);
    expect(upload).toBeGreaterThan(build);
    expect(source).not.toContain('bun run store:build');
    expect(source).not.toContain('bun run status:build');
    expect(source).not.toContain('*.node');
  });

  test('keeps the in-checkout Bun cache out of every git-listed scan', () => {
    const ignore = fs.readFileSync(path.join(repoRoot, '.gitignore'), 'utf8');
    expect(ignore).toMatch(/^\.bun\/$/m);
    for (const [name, job] of sourceJobs) {
      const usesJavaScript = job.steps.some((candidate) => candidate.uses === './.github/actions/setup-js');
      if (!usesJavaScript) continue;
      expect(job.env?.BUN_INSTALL_CACHE_DIR, `${name} Bun cache folder`).toBe(
        '${{ github.workspace }}/.bun/install/cache'
      );
    }
  });
});

describe('push ci workflow coverage', () => {
  const everything = Object.values(jobs).map(commandsOf).join('\n');
  const required: [string, string][] = [
    ['the dashboard build', 'bun run build:all'],
    ['the fast bucket', 'bun run test:fast'],
    ['the slow bucket', 'bun run test:slow'],
    ['the workspace tests', 'cargo test --workspace --locked'],
    ['the history store checks', 'bun run store:check'],
    ['personal details', 'check personal'],
    ['the test inventory', 'check inventory'],
    ['the usage scanner crate', '--manifest-path native/aac-usage/Cargo.toml'],
    ['the Cursor account crate', '--manifest-path native/aac-cursor-account/Cargo.toml'],
    ['the dashboard page crate', '--manifest-path web-dashboard/leptos/Cargo.toml'],
    ['rustfmt', 'cargo fmt'],
    ['the Analytics memory twin', 'memory_twin_whole_pass'],
    ['the R4 scan benches', '--test scan_memory'],
    ['the synthetic-table leg: providers', 'synthetic_rows_join_the_end_of_each_table'],
    ['the synthetic-table leg: views', 'synthetic_provider_reaches_the_registry_and_cards'],
    ['the synthetic-table leg: visibility', 'synthetic_provider_reaches_the_visibility_filter'],
    ['the synthetic-table leg: sources', 'synthetic_usage_log_tool_reaches_the_source_rule'],
    ['the agent parity fixtures', '--features parity-fixtures'],
  ];

  test.each(required)('main runs %s', (_label, command) => {
    expect(everything).toContain(command);
  });

  test('the packaged-build targets run after the build', () => {
    const commands = commandsOf(jobs['rust-dist-tests']);
    expect(commands).toContain('cargo test');
    expect(commands.trim().length).toBeGreaterThan(0);
  });

  test('the Windows suites run on a Windows runner', () => {
    const windows = jobs['windows-tests'];
    expect(windows['runs-on']).toBe('windows-latest');
    expect(commandsOf(windows)).toContain('cargo test --locked --lib -p aac-http');
    expect(commandsOf(windows)).toContain('cargo test --locked -p aac-files');
  });
});
