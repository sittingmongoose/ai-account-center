import { describe, expect, test } from 'bun:test';
import { spawnSync } from 'node:child_process';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';

const repoRoot = path.resolve(import.meta.dir, '../../../..');
const workflowDirectory = path.join(repoRoot, '.github/workflows');
const trustedAuthorGate =
  'contains(fromJSON(\'["COLLABORATOR","MEMBER","OWNER"]\'), github.event.pull_request.author_association)';
const SUBPROCESS_TIMEOUT_MS = 15_000;
const REAL_COMPOSE_PARENT_SHA = 'abf98e2b71f6d6619d434ce86bd23ca578d542c9';
const REAL_COMPOSE_HEAD_SHA = 'd5e287af5d5b7451340190360280d4f8da7fab7f';
const ZERO_SHA = '0000000000000000000000000000000000000000';

const FALLBACK_OLD_COMPOSE = `services:
  ccs:
    image: \${CCS_IMAGE:-ghcr.io/kaitranntt/ccs:latest}
    restart: unless-stopped
    networks:
      - ccs-net

networks:
  ccs-net:
    name: ccs-net
`;

const FALLBACK_NEW_COMPOSE = `services:
  ccs:
    image: \${CCS_IMAGE:-ai-account-center:local}
    restart: unless-stopped
    networks:
      - ccs-net

networks:
  ccs-net:
    name: ccs-net
`;

type Step = {
  id?: string;
  name?: string;
  uses?: string;
  run?: string;
  if?: string;
  'continue-on-error'?: boolean;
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

type ExprContext = Record<string, string | boolean>;

type RunCheckedOptions = {
  cwd?: string;
  env?: Record<string, string>;
  timeoutMs?: number;
  allowFailure?: boolean;
  label?: string;
};

function runChecked(command: string, args: string[], options: RunCheckedOptions = {}) {
  const {
    cwd,
    env,
    timeoutMs = SUBPROCESS_TIMEOUT_MS,
    allowFailure = false,
    label,
  } = options;
  const shown = label ?? `${command} ${args.join(' ')}`;
  const result = spawnSync(command, args, {
    cwd,
    env,
    timeout: timeoutMs,
    killSignal: 'SIGKILL',
    encoding: 'utf8',
  });
  const detail = [
    `command=${shown}`,
    `status=${String(result.status)}`,
    `signal=${String(result.signal)}`,
    result.error ? `error=${result.error.message}` : '',
    `stderr=${(result.stderr ?? '').trim()}`,
  ]
    .filter(Boolean)
    .join(' | ');
  if (result.error) {
    throw new Error(`Subprocess failed or timed out after ${timeoutMs}ms: ${detail}`);
  }
  if (!allowFailure && result.status !== 0) {
    throw new Error(`Subprocess exited non-zero: ${detail}`);
  }
  return { ...result, detail };
}

function truthy(value: string | boolean): boolean {
  if (typeof value === 'boolean') return value;
  return value.length > 0;
}

function tokenizeExpr(expr: string): string[] {
  const tokens: string[] = [];
  let index = 0;
  while (index < expr.length) {
    const ch = expr[index];
    if (/\s/.test(ch)) {
      index += 1;
      continue;
    }
    const two = expr.slice(index, index + 2);
    if (two === '&&' || two === '||' || two === '==' || two === '!=') {
      tokens.push(two);
      index += 2;
      continue;
    }
    if (ch === '(' || ch === ')' || ch === '!') {
      tokens.push(ch);
      index += 1;
      continue;
    }
    if (ch === "'") {
      let end = index + 1;
      while (end < expr.length && expr[end] !== "'") end += 1;
      if (end >= expr.length) throw new Error(`Unterminated string literal in expression: ${expr}`);
      tokens.push(expr.slice(index, end + 1));
      index = end + 1;
      continue;
    }
    const match = /^[A-Za-z_][A-Za-z0-9_.-]*(?:\(\))?/.exec(expr.slice(index));
    if (!match) throw new Error(`Unexpected token at ${index} in expression: ${expr}`);
    tokens.push(match[0]);
    index += match[0].length;
  }
  return tokens;
}

function evalActionsExpr(expr: string, context: ExprContext): string | boolean {
  const tokens = tokenizeExpr(expr);
  let cursor = 0;

  function peek(): string | undefined {
    return tokens[cursor];
  }

  function parseOr(): string | boolean {
    let left = parseAnd();
    while (peek() === '||') {
      cursor += 1;
      const right = parseAnd();
      left = truthy(left) ? left : right;
    }
    return left;
  }

  function parseAnd(): string | boolean {
    let left = parseEquality();
    while (peek() === '&&') {
      cursor += 1;
      const right = parseEquality();
      left = truthy(left) ? right : left;
    }
    return left;
  }

  function parseEquality(): string | boolean {
    let left = parseUnary();
    while (peek() === '==' || peek() === '!=') {
      const op = tokens[cursor++];
      const right = parseUnary();
      left = op === '==' ? left === right : left !== right;
    }
    return left;
  }

  function parseUnary(): string | boolean {
    if (peek() === '!') {
      cursor += 1;
      return !truthy(parseUnary());
    }
    return parsePrimary();
  }

  function parsePrimary(): string | boolean {
    const token = tokens[cursor++];
    if (!token) throw new Error(`Unexpected end of expression: ${expr}`);
    if (token === '(') {
      const inner = parseOr();
      if (tokens[cursor++] !== ')') throw new Error(`Missing closing parenthesis in: ${expr}`);
      return inner;
    }
    if (token.startsWith("'") && token.endsWith("'")) {
      return token.slice(1, -1);
    }
    if (token === 'true') return true;
    if (token === 'false') return false;
    if (Object.prototype.hasOwnProperty.call(context, token)) {
      return context[token];
    }
    throw new Error(`Unknown identifier ${token} in expression: ${expr}`);
  }

  const value = parseOr();
  if (cursor !== tokens.length) {
    throw new Error(`Trailing token ${tokens[cursor]} in expression: ${expr}`);
  }
  return value;
}

function evalActionsTemplate(template: string | boolean, context: ExprContext): string | boolean {
  if (typeof template === 'boolean') return template;
  const full = /^\$\{\{([\s\S]+)\}\}$/.exec(template.trim());
  if (full && !template.slice(3, -2).includes('${{')) {
    return evalActionsExpr(full[1].trim(), context);
  }
  return template.replace(/\$\{\{([\s\S]+?)\}\}/g, (_, inner: string) =>
    String(evalActionsExpr(inner.trim(), context))
  );
}

function evalStepCondition(
  condition: string | undefined,
  state: {
    cancelled: boolean;
    priorFailed: boolean;
    outcomes: Record<string, string>;
  }
): boolean {
  const hasStatusFn = condition !== undefined && /\b(?:success|failure|always|cancelled)\(\)/.test(condition);
  const context: ExprContext = {
    'always()': true,
    'cancelled()': state.cancelled,
    'success()': !state.cancelled && !state.priorFailed,
    'failure()': !state.cancelled && state.priorFailed,
  };
  for (const [id, outcome] of Object.entries(state.outcomes)) {
    context[`steps.${id}.outcome`] = outcome;
    context[`steps.${id}.conclusion`] = outcome;
  }
  if (!condition) {
    return Boolean(context['success()']);
  }
  const inner = condition.trim().startsWith('${{')
    ? evalActionsTemplate(condition, context)
    : evalActionsExpr(condition, context);
  return hasStatusFn ? truthy(inner) : Boolean(context['success()']) && truthy(inner);
}

const source = fs.readFileSync(path.join(workflowDirectory, 'push-ci.yml'), 'utf8');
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
  return runChecked('bash', ['-c', gate.run!], {
    env: { PATH: process.env.PATH ?? '', TRUSTED: String(trusted), RESULTS: resultList },
    allowFailure: true,
    label: 'bash -c <ci-gate>',
  });
}

function runFastBucket(options: { ceiling: string; bunExit: number }) {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-fast-bucket-'));
  try {
    const binDirectory = path.join(directory, 'bin');
    fs.mkdirSync(binDirectory);
    const stub = path.join(binDirectory, 'bun');
    fs.writeFileSync(stub, `#!/bin/sh\nexit ${options.bunExit}\n`, { mode: 0o755 });
    const result = runChecked(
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
        allowFailure: true,
        label: 'bash -c <fast-bucket>',
      }
    );
    const timing = JSON.parse(fs.readFileSync(path.join(directory, 'fast-bucket.json'), 'utf8'));
    return { status: result.status, detail: result.detail, timing };
  } finally {
    fs.rmSync(directory, { recursive: true, force: true });
  }
}

function historicalComposeBlobs(): { oldCompose: string; newCompose: string } {
  const hasBoth =
    runChecked('git', ['cat-file', '-e', `${REAL_COMPOSE_PARENT_SHA}^{commit}`], {
      cwd: repoRoot,
      allowFailure: true,
    }).status === 0 &&
    runChecked('git', ['cat-file', '-e', `${REAL_COMPOSE_HEAD_SHA}^{commit}`], {
      cwd: repoRoot,
      allowFailure: true,
    }).status === 0;
  if (!hasBoth) {
    return { oldCompose: FALLBACK_OLD_COMPOSE, newCompose: FALLBACK_NEW_COMPOSE };
  }
  const oldCompose = runChecked('git', ['show', `${REAL_COMPOSE_PARENT_SHA}:docker/compose.yaml`], {
    cwd: repoRoot,
  }).stdout;
  const newCompose = runChecked('git', ['show', `${REAL_COMPOSE_HEAD_SHA}:docker/compose.yaml`], {
    cwd: repoRoot,
  }).stdout;
  return { oldCompose, newCompose };
}

function initGitRepo(directory: string) {
  runChecked('git', ['init', '-b', 'main'], { cwd: directory });
  runChecked('git', ['config', 'user.name', 'Test Fixture'], { cwd: directory });
  runChecked('git', ['config', 'user.email', 'fixture@example.invalid'], { cwd: directory });
  runChecked('git', ['config', 'commit.gpgsign', 'false'], { cwd: directory });
}

function commitFile(directory: string, relativePath: string, content: string, message: string): string {
  const fullPath = path.join(directory, relativePath);
  fs.mkdirSync(path.dirname(fullPath), { recursive: true });
  fs.writeFileSync(fullPath, content, 'utf8');
  runChecked('git', ['add', relativePath], { cwd: directory });
  runChecked('git', ['commit', '-m', message], { cwd: directory });
  return runChecked('git', ['rev-parse', 'HEAD'], { cwd: directory }).stdout.trim();
}

function runGuardStep(script: string, cwd: string, env: Record<string, string>, label: string) {
  const outputDir = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-guard-out-'));
  const outputPath = path.join(outputDir, 'github-output.txt');
  fs.writeFileSync(outputPath, '', 'utf8');
  try {
    const result = runChecked('bash', ['-c', script], {
      cwd,
      env: {
        PATH: process.env.PATH ?? '',
        GITHUB_OUTPUT: outputPath,
        ...env,
      },
      allowFailure: true,
      label,
    });
    const outputs: Record<string, string> = {};
    for (const line of fs.readFileSync(outputPath, 'utf8').split(/\r?\n/)) {
      const sep = line.indexOf('=');
      if (sep > 0) {
        outputs[line.slice(0, sep)] = line.slice(sep + 1);
      }
    }
    return { ...result, outputs };
  } finally {
    fs.rmSync(outputDir, { recursive: true, force: true });
  }
}

describe('push ci workflow policy', () => {
  test('checks main pushes, pull requests and manual dispatch', () => {
    expect(Object.keys(workflow.on).sort()).toEqual(['pull_request', 'push', 'workflow_dispatch']);
    expect((workflow.on.push as { branches: string[] }).branches).toEqual(['main']);
    expect(workflow.concurrency!['cancel-in-progress']).toContain('refs/heads/main');
  });

  test('every workflow triggered by main pushes gives each main commit its own non-cancelling group and keeps PR supersession', () => {
    const files = fs.readdirSync(workflowDirectory).filter((file) => /\.ya?ml$/.test(file));
    const mainPushWorkflows: [string, Workflow][] = [];
    for (const file of files) {
      const parsed = Bun.YAML.parse(fs.readFileSync(path.join(workflowDirectory, file), 'utf8')) as Workflow;
      const push = parsed.on?.push as { branches?: string[] } | null | undefined;
      if (push !== undefined && (push === null || !push.branches || push.branches.includes('main'))) {
        mainPushWorkflows.push([file, parsed]);
      }
    }
    expect(mainPushWorkflows.map(([file]) => file).sort()).toEqual([
      'breaking-change-guard.yml',
      'docs-parity.yml',
      'push-ci.yml',
    ]);

    const mainShas = [
      '1111111111111111111111111111111111111111',
      '2222222222222222222222222222222222222222',
      '3333333333333333333333333333333333333333',
    ];
    for (const [file, parsed] of mainPushWorkflows) {
      expect(parsed.concurrency, `${file} must configure concurrency`).toBeDefined();
      const groups = new Set<string>();
      for (const [idx, sha] of mainShas.entries()) {
        const ctx: ExprContext = {
          'github.event_name': 'push',
          'github.ref': 'refs/heads/main',
          'github.sha': sha,
          'github.run_id': String(1000 + idx),
        };
        const group = String(evalActionsTemplate(parsed.concurrency!.group, ctx));
        const cancel = Boolean(evalActionsTemplate(parsed.concurrency!['cancel-in-progress'], ctx));
        expect(cancel, `${file} must not cancel main push runs`).toBe(false);
        groups.add(group);
      }
      expect(
        groups.size,
        `${file} must give each main push its own concurrency group so a third push never drops a pending run`
      ).toBe(mainShas.length);

      if (parsed.on.pull_request !== undefined) {
        const prGroup1 = String(
          evalActionsTemplate(parsed.concurrency!.group, {
            'github.event_name': 'pull_request',
            'github.ref': 'refs/pull/42/merge',
            'github.sha': mainShas[0],
            'github.run_id': '2001',
          })
        );
        const prGroup2 = String(
          evalActionsTemplate(parsed.concurrency!.group, {
            'github.event_name': 'pull_request',
            'github.ref': 'refs/pull/42/merge',
            'github.sha': mainShas[1],
            'github.run_id': '2002',
          })
        );
        const prCancel = Boolean(
          evalActionsTemplate(parsed.concurrency!['cancel-in-progress'], {
            'github.event_name': 'pull_request',
            'github.ref': 'refs/pull/42/merge',
            'github.sha': mainShas[1],
            'github.run_id': '2002',
          })
        );
        expect(prGroup2, `${file} must share one concurrency group per PR`).toBe(prGroup1);
        expect(prCancel, `${file} must supersede older runs on the same PR`).toBe(true);
      }
    }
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
    const pass = runGate(true, allSuccess);
    expect(pass.status, pass.detail).toBe(0);
    for (const outcome of ['skipped', 'failure', 'cancelled']) {
      const result = runGate(true, { ...allSuccess, [names[0]]: outcome });
      expect(result.status, `a trusted run with ${names[0]} ${outcome}: ${result.detail}`).toBe(1);
      expect(result.stdout).toContain(names[0]);
    }
    const allSkipped = Object.fromEntries(names.map((name) => [name, 'skipped']));
    const fork = runGate(false, allSkipped);
    expect(fork.status, `a reviewed-fork pull request: ${fork.detail}`).toBe(0);
  });

  test('a fast bucket over its ceiling fails the job and under it passes', () => {
    const over = runFastBucket({ ceiling: '-1', bunExit: 0 });
    expect(over.status, over.detail).toBe(1);
    expect(over.timing.ceilingSeconds).toBe(-1);

    const within = runFastBucket({ ceiling: '180', bunExit: 0 });
    expect(within.status, within.detail).toBe(0);

    const failed = runFastBucket({ ceiling: '180', bunExit: 3 });
    expect(failed.status, failed.detail).toBe(3);
    expect(failed.timing.testStatus).toBe(3);
  });

  test('runs the slow bucket after a fast failure when preparation succeeded and keeps the job red', () => {
    const prepare = step('test', 'Restore executable bits on native binaries');
    const fast = step('test', 'Test fast bucket with perf budget');
    const slow = step('test', 'Test slow bucket');

    expect(fast['continue-on-error']).not.toBe(true);
    expect(prepare.id, 'prepare step must have an id for slow-bucket gating').toBeTruthy();
    expect(fast.id, 'fast step must have an id for slow-bucket gating').toBeTruthy();

    const prepId = prepare.id!;
    const fastId = fast.id!;
    expect(
      evalStepCondition(slow.if, {
        cancelled: false,
        priorFailed: false,
        outcomes: { [prepId]: 'success', [fastId]: 'success' },
      }),
      'slow runs when prepare and fast succeed'
    ).toBe(true);
    expect(
      evalStepCondition(slow.if, {
        cancelled: false,
        priorFailed: true,
        outcomes: { [prepId]: 'success', [fastId]: 'failure' },
      }),
      'slow still runs when fast fails after prepare succeeded'
    ).toBe(true);
    expect(
      evalStepCondition(slow.if, {
        cancelled: false,
        priorFailed: true,
        outcomes: { [prepId]: 'failure', [fastId]: 'skipped' },
      }),
      'slow does not run when dist preparation failed'
    ).toBe(false);
    expect(
      evalStepCondition(slow.if, {
        cancelled: false,
        priorFailed: true,
        outcomes: { [prepId]: 'skipped', [fastId]: 'skipped' },
      }),
      'slow does not run when checkout or runner build failed before preparation'
    ).toBe(false);
    expect(
      evalStepCondition(slow.if, {
        cancelled: true,
        priorFailed: true,
        outcomes: { [prepId]: 'success', [fastId]: 'failure' },
      }),
      'slow does not run when the workflow is cancelled'
    ).toBe(false);

    const names = sourceJobs.map(([name]) => name);
    const failedTest = Object.fromEntries(names.map((name) => [name, name === 'test' ? 'failure' : 'success']));
    const gate = runGate(true, failedTest);
    expect(gate.status, gate.detail).toBe(1);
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

  test('bounded subprocess helper reports command, status, signal and stderr on failure and timeout', () => {
    expect(() =>
      runChecked('bash', ['-c', 'echo boom-stderr >&2; exit 7'], { label: 'failing-probe' })
    ).toThrow(/command=failing-probe.*status=7.*signal=null.*stderr=boom-stderr/);

    expect(() =>
      runChecked('bash', ['-c', 'echo slow-stderr >&2; sleep 5'], {
        timeoutMs: 150,
        label: 'timeout-probe',
      })
    ).toThrow(/command=timeout-probe.*status=.*signal=SIGKILL.*stderr=slow-stderr/);
  });
});

describe('breaking-change guard compose fixtures', () => {
  const guardSource = fs.readFileSync(path.join(workflowDirectory, 'breaking-change-guard.yml'), 'utf8');
  const guardWorkflow = Bun.YAML.parse(guardSource) as Workflow;
  const guardSteps = guardWorkflow.jobs.guard.steps;
  const contractStep = guardSteps.find((candidate) => candidate.id === 'contract')!;
  const markerStep = guardSteps.find(
    (candidate) => candidate.name === 'Require breaking-change commit marker if contract changed'
  )!;
  const { oldCompose, newCompose } = historicalComposeBlobs();

  test('catches the real d5e287af5 Compose image rename on push and PR pinned base SHA, and accepts a breaking marker', () => {
    expect(contractStep.env?.PR_BASE_SHA).toBe('${{ github.event.pull_request.base.sha }}');
    expect(contractStep.env?.PUSH_CREATED).toBe('${{ github.event.created }}');

    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-compose-rename-'));
    try {
      initGitRepo(root);
      const baseSha = commitFile(root, 'docker/compose.yaml', oldCompose, 'chore: base compose');
      commitFile(root, 'docker/compose.yaml', newCompose, 'feat: rename product and refine account dashboard');

      const pushCheck = runGuardStep(
        contractStep.run!,
        root,
        { EVENT_NAME: 'push', PUSH_BEFORE: baseSha, PUSH_CREATED: 'false' },
        'compose-guard:push-rename'
      );
      expect(pushCheck.status, pushCheck.detail).toBe(0);
      expect(pushCheck.outputs.breaking).toBe('1');
      expect(pushCheck.outputs.base).toBe(baseSha);
      expect(pushCheck.stdout).toContain("'ghcr.io/kaitranntt/ccs' -> 'ai-account-center'");

      const pushMarker = runGuardStep(
        markerStep.run!,
        root,
        { BASE: pushCheck.outputs.base, EVENT_NAME: 'push', PUSH_BEFORE: baseSha },
        'compose-guard:push-marker-unmarked'
      );
      expect(pushMarker.status, pushMarker.detail).toBe(1);

      const prCheck = runGuardStep(
        contractStep.run!,
        root,
        { EVENT_NAME: 'pull_request', PR_BASE_SHA: baseSha, BASE_REF: 'main' },
        'compose-guard:pr-rename'
      );
      expect(prCheck.status, prCheck.detail).toBe(0);
      expect(prCheck.outputs.breaking).toBe('1');
      expect(prCheck.outputs.base).toBe(baseSha);

      const prMarker = runGuardStep(
        markerStep.run!,
        root,
        { BASE: prCheck.outputs.base, EVENT_NAME: 'pull_request', PR_BASE_SHA: baseSha, BASE_REF: 'main' },
        'compose-guard:pr-marker-unmarked'
      );
      expect(prMarker.status, prMarker.detail).toBe(1);

      runChecked('git', ['commit', '--amend', '-m', 'feat!: rename product and refine account dashboard'], {
        cwd: root,
      });
      const marked = runGuardStep(
        markerStep.run!,
        root,
        { BASE: pushCheck.outputs.base, EVENT_NAME: 'push', PUSH_BEFORE: baseSha },
        'compose-guard:push-marker-marked'
      );
      expect(marked.status, marked.detail).toBe(0);
    } finally {
      fs.rmSync(root, { recursive: true, force: true });
    }
  });

  test('fails with the missing SHA when a non-zero base commit is unavailable locally and cannot be fetched', () => {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-compose-missing-'));
    try {
      const origin = path.join(root, 'origin.git');
      const work = path.join(root, 'work');
      fs.mkdirSync(origin);
      fs.mkdirSync(work);
      runChecked('git', ['init', '--bare'], { cwd: origin });
      initGitRepo(work);
      commitFile(work, 'docker/compose.yaml', newCompose, 'feat: rename product and refine account dashboard');
      runChecked('git', ['remote', 'add', 'origin', origin], { cwd: work });

      const missing = runGuardStep(
        contractStep.run!,
        work,
        { EVENT_NAME: 'push', PUSH_BEFORE: REAL_COMPOSE_PARENT_SHA, PUSH_CREATED: 'false' },
        'compose-guard:missing-base'
      );
      expect(missing.status, missing.detail).not.toBe(0);
      expect(`${missing.stdout}\n${missing.stderr}`).toContain(REAL_COMPOSE_PARENT_SHA);
      expect(missing.outputs.breaking).not.toBe('0');
    } finally {
      fs.rmSync(root, { recursive: true, force: true });
    }
  });

  test('recovers a missing non-zero base commit through read-only fetch and still flags the breaking rename', () => {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-compose-fetch-'));
    try {
      const origin = path.join(root, 'origin.git');
      const seed = path.join(root, 'seed');
      const work = path.join(root, 'work');
      fs.mkdirSync(origin);
      fs.mkdirSync(seed);
      fs.mkdirSync(work);
      runChecked('git', ['init', '--bare'], { cwd: origin });
      runChecked('git', ['config', 'uploadpack.allowAnySHA1InWant', 'true'], { cwd: origin });

      initGitRepo(seed);
      const ancestor = commitFile(seed, 'README.md', 'seed\n', 'chore: root');
      const oldSha = commitFile(seed, 'docker/compose.yaml', oldCompose, 'chore: old compose');
      runChecked('git', ['remote', 'add', 'origin', origin], { cwd: seed });
      runChecked('git', ['push', 'origin', `${oldSha}:refs/keep/rewritten`], { cwd: seed });
      runChecked('git', ['reset', '--hard', ancestor], { cwd: seed });
      commitFile(seed, 'docker/compose.yaml', newCompose, 'feat: rename product and refine account dashboard');
      runChecked('git', ['push', 'origin', 'HEAD:refs/heads/main'], { cwd: seed });

      initGitRepo(work);
      runChecked('git', ['remote', 'add', 'origin', origin], { cwd: work });
      runChecked('git', ['fetch', '--no-tags', 'origin', 'refs/heads/main'], { cwd: work });
      runChecked('git', ['checkout', '--detach', 'FETCH_HEAD'], { cwd: work });
      expect(
        runChecked('git', ['cat-file', '-e', `${oldSha}^{commit}`], { cwd: work, allowFailure: true }).status
      ).not.toBe(0);

      const recovered = runGuardStep(
        contractStep.run!,
        work,
        { EVENT_NAME: 'push', PUSH_BEFORE: oldSha, PUSH_CREATED: 'false' },
        'compose-guard:recover-base'
      );
      expect(recovered.status, recovered.detail).toBe(0);
      expect(recovered.outputs.breaking).toBe('1');
      expect(recovered.outputs.base).toBe(oldSha);

      const marker = runGuardStep(
        markerStep.run!,
        work,
        { BASE: recovered.outputs.base, EVENT_NAME: 'push', PUSH_BEFORE: oldSha },
        'compose-guard:recover-marker'
      );
      expect(marker.status, marker.detail).toBe(1);
    } finally {
      fs.rmSync(root, { recursive: true, force: true });
    }
  });

  test('treats Compose as newly added only when the base commit is proven to lack it or the push reports ref creation', () => {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-compose-new-'));
    try {
      initGitRepo(root);
      const withoutCompose = commitFile(root, 'README.md', 'initial\n', 'chore: init');
      commitFile(root, 'docker/compose.yaml', newCompose, 'feat: add compose');

      const newlyAdded = runGuardStep(
        contractStep.run!,
        root,
        { EVENT_NAME: 'push', PUSH_BEFORE: withoutCompose, PUSH_CREATED: 'false' },
        'compose-guard:new-file'
      );
      expect(newlyAdded.status, newlyAdded.detail).toBe(0);
      expect(newlyAdded.outputs.breaking).toBe('0');

      const createdRef = runGuardStep(
        contractStep.run!,
        root,
        { EVENT_NAME: 'push', PUSH_BEFORE: ZERO_SHA, PUSH_CREATED: 'true' },
        'compose-guard:ref-creation'
      );
      expect(createdRef.status, createdRef.detail).toBe(0);
      expect(createdRef.outputs.breaking).toBe('0');
    } finally {
      fs.rmSync(root, { recursive: true, force: true });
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
