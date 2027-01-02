import { describe, expect, setDefaultTimeout, test } from 'bun:test';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import {
  PROCESS_GROUP_REAP_TIMEOUT_MS,
  STREAM_CLOSE_TIMEOUT_MS,
  SUBPROCESS_TIMEOUT_MS,
  TEST_TIMEOUT_MS,
  installProcessGroupCleanup,
  runChecked,
} from './bounded-subprocess';

const repoRoot = path.resolve(import.meta.dir, '../../../..');
const workflowDirectory = path.join(repoRoot, '.github/workflows');
const trustedAuthorGate =
  'contains(fromJSON(\'["COLLABORATOR","MEMBER","OWNER"]\'), github.event.pull_request.author_association)';
setDefaultTimeout(TEST_TIMEOUT_MS);
installProcessGroupCleanup();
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
  'working-directory'?: string;
  'timeout-minutes'?: number;
  with?: Record<string, unknown>;
  env?: Record<string, string>;
};
type RunDefaults = { run?: { 'working-directory'?: string } };
type Job = {
  name?: string;
  if?: string;
  needs?: string[];
  outputs?: Record<string, string>;
  permissions?: string | Record<string, string>;
  'continue-on-error'?: boolean;
  'runs-on': string;
  'timeout-minutes'?: number;
  env?: Record<string, string>;
  defaults?: RunDefaults;
  strategy?: { 'fail-fast'?: boolean; matrix?: Record<string, (string | number)[] | string> };
  steps: Step[];
};
type Workflow = {
  on: Record<string, unknown>;
  permissions?: Record<string, string>;
  concurrency?: { group: string; 'cancel-in-progress': string | boolean };
  defaults?: RunDefaults;
  jobs: Record<string, Job>;
};

type ExprContext = Record<string, string | boolean>;


function truthy(value: unknown): boolean {
  if (typeof value === 'boolean') return value;
  if (typeof value === 'string') return value.length > 0;
  if (Array.isArray(value)) return value.length > 0;
  return value !== null && value !== undefined;
}

function actionsEqual(left: unknown, right: unknown): boolean {
  if (typeof left === 'string' && typeof right === 'string') {
    return left.toLowerCase() === right.toLowerCase();
  }
  return left === right;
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
    if (ch === '(' || ch === ')' || ch === '!' || ch === ',') {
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

function evalActionsExpr(expr: string, context: ExprContext): unknown {
  const tokens = tokenizeExpr(expr);
  let cursor = 0;

  function peek(): string | undefined {
    return tokens[cursor];
  }

  function parseOr(): unknown {
    let left = parseAnd();
    while (peek() === '||') {
      cursor += 1;
      const right = parseAnd();
      left = truthy(left) ? left : right;
    }
    return left;
  }

  function parseAnd(): unknown {
    let left = parseEquality();
    while (peek() === '&&') {
      cursor += 1;
      const right = parseEquality();
      left = truthy(left) ? right : left;
    }
    return left;
  }

  function parseEquality(): unknown {
    let left = parseUnary();
    while (peek() === '==' || peek() === '!=') {
      const op = tokens[cursor++];
      const right = parseUnary();
      left = op === '==' ? actionsEqual(left, right) : !actionsEqual(left, right);
    }
    return left;
  }

  function parseUnary(): unknown {
    if (peek() === '!') {
      cursor += 1;
      return !truthy(parseUnary());
    }
    return parsePrimary();
  }

  function parsePrimary(): unknown {
    const token = tokens[cursor++];
    if (!token) throw new Error(`Unexpected end of expression: ${expr}`);
    if (token === '(') {
      const inner = parseOr();
      if (tokens[cursor++] !== ')') throw new Error(`Missing closing parenthesis in: ${expr}`);
      return inner;
    }
    if (token === 'contains' || token === 'contains(' || token === 'fromJSON' || token === 'fromJSON(') {
      if (peek() === '(') cursor += 1;
      const args: unknown[] = [];
      if (peek() !== ')') {
        args.push(parseOr());
        while (peek() === ',') {
          cursor += 1;
          args.push(parseOr());
        }
      }
      if (tokens[cursor++] !== ')') throw new Error(`Missing closing parenthesis in: ${expr}`);
      if (token.startsWith('fromJSON')) {
        const raw = args[0];
        if (typeof raw !== 'string') throw new Error(`fromJSON argument must be a string in expression: ${expr}`);
        return JSON.parse(raw) as unknown;
      }
      const [haystack, needle] = args;
      if (Array.isArray(haystack)) {
        return haystack.some((entry) => actionsEqual(entry, needle));
      }
      if (typeof haystack === 'string') {
        if (typeof needle !== 'string') throw new Error(`contains needle must be a string for a string haystack in expression: ${expr}`);
        return haystack.toLowerCase().includes(needle.toLowerCase());
      }
      throw new Error(`contains requires an array or string haystack in expression: ${expr}`);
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

function evalActionsTemplate(template: string | boolean, context: ExprContext): unknown {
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
const preLandJob = 'mac-tests';
const macLimited = [
  'cargo test --locked -p aac-agent --lib --no-fail-fast -- signin_session failover::table_tests',
  'cargo test --locked -p aac-agent --test signin_cancel --test antigravity_verb --no-fail-fast',
  'cargo test --locked -p aac-http --lib --no-fail-fast -- lifecycle_jobs signin_callbacks',
  'cargo test --locked -p aac-files --lib profile_writes:: --no-fail-fast',
  'cargo test --locked -p aac-http --test it --no-fail-fast -- config_settings_routes',
  'cargo test --locked -p aac-agent --lib apps:: --no-fail-fast',
  'cargo test --locked -p aac-agent --test apps_update --features parity-fixtures --no-fail-fast',
  'cargo test --locked --manifest-path native/aac-usage/Cargo.toml --no-fail-fast',
  'cargo clippy --locked -p aac-http --all-targets -- -D warnings',
  'cargo clippy --locked --manifest-path native/aac-usage/Cargo.toml --all-targets -- -D warnings',
];
const everyEventJobs = sourceJobs.filter(([name]) => name !== preLandJob);

function commandsOf(job: Job): string {
  return job.steps.map((step) => step.run ?? '').join('\n');
}

function step(jobName: string, stepName: string): Step {
  const found = jobs[jobName].steps.find((candidate) => candidate.name === stepName);
  if (!found) throw new Error(`${jobName} has no step named ${stepName}`);
  return found;
}

async function runGate(trusted: boolean, results: Record<string, string>, eventName: string, proven?: string) {
  const gate = step('ci-gate', 'Verify every applicable job succeeded');
  expect(gate.env!.NEEDS).toBe('${{ toJSON(needs) }}');
  const needs = Object.fromEntries(
    jobs['ci-gate'].needs!.map((name) => [
      name,
      { result: results[name], outputs: name === 'landed' && proven !== undefined ? { proven } : {} },
    ])
  );
  const event = evalActionsTemplate(String(gate.env!.EVENT_NAME ?? ''), { 'github.event_name': eventName });
  return runChecked('bash', ['-c', gate.run!], {
    env: { PATH: process.env.PATH ?? '', TRUSTED: String(trusted), NEEDS: JSON.stringify(needs), EVENT_NAME: String(event) },
    allowFailure: true,
    label: 'bash -c <ci-gate>',
  });
}

async function runFastBucket(options: { ceiling: string; bunExit: number }) {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-fast-bucket-'));
  try {
    const binDirectory = path.join(directory, 'bin');
    fs.mkdirSync(binDirectory);
    const stub = path.join(binDirectory, 'bun');
    fs.writeFileSync(stub, `#!/bin/sh\nexit ${options.bunExit}\n`, { mode: 0o755 });
    const result = await runChecked(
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

let cachedHistoricalBlobs: Promise<{ oldCompose: string; newCompose: string }> | null = null;

function historicalComposeBlobs(): Promise<{ oldCompose: string; newCompose: string }> {
  if (!cachedHistoricalBlobs) {
    cachedHistoricalBlobs = (async () => {
      const parentCheck = await runChecked('git', ['cat-file', '-e', `${REAL_COMPOSE_PARENT_SHA}^{commit}`], {
        cwd: repoRoot,
        allowFailure: true,
      });
      const headCheck = await runChecked('git', ['cat-file', '-e', `${REAL_COMPOSE_HEAD_SHA}^{commit}`], {
        cwd: repoRoot,
        allowFailure: true,
      });
      if (parentCheck.status !== 0 || headCheck.status !== 0) {
        return { oldCompose: FALLBACK_OLD_COMPOSE, newCompose: FALLBACK_NEW_COMPOSE };
      }
      const oldCompose = (
        await runChecked('git', ['show', `${REAL_COMPOSE_PARENT_SHA}:docker/compose.yaml`], {
          cwd: repoRoot,
        })
      ).stdout;
      const newCompose = (
        await runChecked('git', ['show', `${REAL_COMPOSE_HEAD_SHA}:docker/compose.yaml`], {
          cwd: repoRoot,
        })
      ).stdout;
      return { oldCompose, newCompose };
    })();
  }
  return cachedHistoricalBlobs;
}

async function initGitRepo(directory: string) {
  await runChecked('git', ['init', '-b', 'main'], { cwd: directory });
  await runChecked('git', ['config', 'user.name', 'Test Fixture'], { cwd: directory });
  await runChecked('git', ['config', 'user.email', 'fixture@example.invalid'], { cwd: directory });
  await runChecked('git', ['config', 'commit.gpgsign', 'false'], { cwd: directory });
}

async function commitFile(
  directory: string,
  relativePath: string,
  content: string,
  message: string
): Promise<string> {
  const fullPath = path.join(directory, relativePath);
  fs.mkdirSync(path.dirname(fullPath), { recursive: true });
  fs.writeFileSync(fullPath, content, 'utf8');
  await runChecked('git', ['add', relativePath], { cwd: directory });
  await runChecked('git', ['commit', '-m', message], { cwd: directory });
  return (await runChecked('git', ['rev-parse', 'HEAD'], { cwd: directory })).stdout.trim();
}

async function runGuardStep(script: string, cwd: string, env: Record<string, string>, label: string) {
  const outputDir = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-guard-out-'));
  const outputPath = path.join(outputDir, 'github-output.txt');
  fs.writeFileSync(outputPath, '', 'utf8');
  try {
    const result = await runChecked('bash', ['-c', script], {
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

  test('every workflow triggered by main pushes gives each main run its own non-cancelling group even at the same SHA and keeps PR supersession', () => {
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

      const distinctShaGroups = new Set<string>();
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
        distinctShaGroups.add(group);
      }
      expect(
        distinctShaGroups.size,
        `${file} must give each distinct-SHA main push its own concurrency group`
      ).toBe(mainShas.length);

      const sameShaPushGroups = new Set<string>();
      for (const runId of ['3001', '3002', '3003']) {
        const ctx: ExprContext = {
          'github.event_name': 'push',
          'github.ref': 'refs/heads/main',
          'github.sha': REAL_COMPOSE_HEAD_SHA,
          'github.run_id': runId,
        };
        const group = String(evalActionsTemplate(parsed.concurrency!.group, ctx));
        const cancel = Boolean(evalActionsTemplate(parsed.concurrency!['cancel-in-progress'], ctx));
        expect(cancel, `${file} must not cancel same-SHA main pushes`).toBe(false);
        sameShaPushGroups.add(group);
      }
      expect(
        sameShaPushGroups.size,
        `${file} must give three main pushes at the same SHA three distinct non-cancelling groups`
      ).toBe(3);

      const sameShaMixedGroups = new Set<string>();
      const mixedRuns: [string, string][] = [
        ['push', '4001'],
        ['workflow_dispatch', '4002'],
        ['workflow_dispatch', '4003'],
      ];
      for (const [eventName, runId] of mixedRuns) {
        const ctx: ExprContext = {
          'github.event_name': eventName,
          'github.ref': 'refs/heads/main',
          'github.sha': REAL_COMPOSE_HEAD_SHA,
          'github.run_id': runId,
        };
        const group = String(evalActionsTemplate(parsed.concurrency!.group, ctx));
        const cancel = Boolean(evalActionsTemplate(parsed.concurrency!['cancel-in-progress'], ctx));
        expect(cancel, `${file} must not cancel main ${eventName} runs`).toBe(false);
        sameShaMixedGroups.add(group);
      }
      expect(
        sameShaMixedGroups.size,
        `${file} must give same-SHA push and workflow_dispatch runs on main three distinct groups`
      ).toBe(3);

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

      const branchGroup1 = String(
        evalActionsTemplate(parsed.concurrency!.group, {
          'github.event_name': 'workflow_dispatch',
          'github.ref': 'refs/heads/feature-branch',
          'github.sha': mainShas[0],
          'github.run_id': '5001',
        })
      );
      const branchGroup2 = String(
        evalActionsTemplate(parsed.concurrency!.group, {
          'github.event_name': 'workflow_dispatch',
          'github.ref': 'refs/heads/feature-branch',
          'github.sha': mainShas[1],
          'github.run_id': '5002',
        })
      );
      const branchCancel = Boolean(
        evalActionsTemplate(parsed.concurrency!['cancel-in-progress'], {
          'github.event_name': 'workflow_dispatch',
          'github.ref': 'refs/heads/feature-branch',
          'github.sha': mainShas[1],
          'github.run_id': '5002',
        })
      );
      expect(branchGroup2, `${file} must keep non-main refs keyed on github.ref`).toBe(branchGroup1);
      expect(branchCancel, `${file} must keep cancellation enabled on non-main refs`).toBe(true);
    }
  });

  test('runs on hosted runners, reads only, and publishes nothing', () => {
    expect(source).not.toContain('self-hosted');
    expect(workflow.permissions).toEqual({ contents: 'read' });
    expect(
      source
        .split('\n')
        .filter((line) => /^\s*[\w-]+:\s*write\s*$/.test(line))
        .map((line) => line.trim())
    ).toEqual(['statuses: write']);
    for (const [name, job] of Object.entries(jobs)) {
      const permissions: Record<string, Job['permissions']> = {
        landed: { contents: 'read', statuses: 'read' },
        'ci-gate': { statuses: 'write' },
      };
      expect(job.permissions, `${name} permissions`).toEqual(permissions[name]);
    }
    expect(source).not.toMatch(
      /npm publish|semantic-release|gh release|docker\/build-push-action|action-gh-release/
    );
    for (const [name, job] of Object.entries(jobs)) {
      expect(job['runs-on'], `${name} runner`).toBe(
        name === 'mac-tests' || name === 'mac-tray-checks'
          ? 'macos-latest'
          : name.startsWith('windows-') ? 'windows-latest' : 'ubuntu-latest'
      );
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
    for (const [name, job] of everyEventJobs) {
      expect(job.if, `${name} must gate source execution`).toContain(trustedAuthorGate);
      expect(job.if, `${name} must still run on pushes`).toContain("github.event_name != 'pull_request'");
    }
    for (const [name, job] of sourceJobs) {
      for (const checkout of job.steps.filter((candidate) => candidate.uses?.startsWith('actions/checkout@'))) {
        expect(checkout.with?.['persist-credentials'], `${name} checkout`).toBe(false);
      }
    }
    expect(jobs['ci-gate'].if).toBe('always()');
    expect(jobs['ci-gate'].steps.some((candidate) => candidate.uses?.startsWith('actions/checkout@'))).toBe(false);
  });

  test('the gate needs every job and passes only when each reports success', async () => {
    const names = sourceJobs.map(([name]) => name).sort();
    expect([...jobs['ci-gate'].needs!].sort()).toEqual(names);

    const allSuccess = Object.fromEntries(names.map((name) => [name, 'success']));
    for (const eventName of ['workflow_dispatch', 'push', 'pull_request']) {
      const pass = await runGate(true, allSuccess, eventName);
      expect(pass.status, pass.detail).toBe(0);
      for (const name of names) {
        for (const outcome of ['failure', 'cancelled', 'skipped']) {
          const allowed = name === preLandJob && outcome === 'skipped' && eventName !== 'workflow_dispatch';
          const result = await runGate(true, { ...allSuccess, [name]: outcome }, eventName);
          expect(result.status, `${eventName} with ${name} ${outcome}: ${result.detail}`).toBe(allowed ? 0 : 1);
          expect(result.stdout).toContain(`${name} did not ${allowed ? 'run' : 'succeed'}`);
        }
      }
    }
    const landedOnly = Object.fromEntries(names.map((name) => [name, name === 'landed' ? 'success' : 'skipped']));
    const provenTwice = await runGate(true, landedOnly, 'push', 'true');
    expect(provenTwice.status, `a commit with both marks: ${provenTwice.detail}`).toBe(0);
    for (const unproven of ['false', '', undefined]) {
      expect((await runGate(true, landedOnly, 'push', unproven)).status, `proven ${unproven}`).toBe(1);
    }
    for (const name of names) {
      for (const outcome of ['failure', 'cancelled']) {
        const result = await runGate(true, { ...landedOnly, [name]: outcome }, 'push', 'true');
        expect(result.status, `with both marks, ${name} ${outcome}: ${result.detail}`).toBe(1);
        expect(result.stdout).toContain(`${name} did not succeed`);
      }
    }

    const allSkipped = Object.fromEntries(names.map((name) => [name, 'skipped']));
    const fork = await runGate(false, allSkipped, 'pull_request');
    expect(fork.status, `a reviewed-fork pull request: ${fork.detail}`).toBe(0);
  });

  test('a fast bucket over its ceiling fails the job and under it passes', async () => {
    const over = await runFastBucket({ ceiling: '-1', bunExit: 0 });
    expect(over.status, over.detail).toBe(1);
    expect(over.timing.ceilingSeconds).toBe(-1);

    const within = await runFastBucket({ ceiling: '180', bunExit: 0 });
    expect(within.status, within.detail).toBe(0);

    const failed = await runFastBucket({ ceiling: '180', bunExit: 3 });
    expect(failed.status, failed.detail).toBe(3);
    expect(failed.timing.testStatus).toBe(3);
  });

  test('runs the slow bucket after a fast failure when preparation succeeded and keeps the job red', async () => {
    const prepare = step('test', 'Fetch the built dashboard');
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
    const gate = await runGate(true, failedTest, 'push');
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
    const fetchTheBuild = everyEventJobs
      .filter(([, job]) => job.steps.some((candidate) => candidate.uses === './.github/actions/built-dist'))
      .map(([name]) => name);
    expect(fetchTheBuild).toEqual(['copied-dist', 'test', 'rust-dist-tests']);
    for (const [name, job] of everyEventJobs) {
      if (name === 'landed') continue;
      expect(job.needs, name).toEqual(fetchTheBuild.includes(name) ? ['landed', 'build'] : ['landed']);
    }
    expect(jobs.landed.needs).toBeUndefined();
  });

  test('the workspace tests leave out exactly the server tests that read the built page', () => {
    const serverTests = fs.readFileSync(path.join(repoRoot, 'crates/aac-xtask/tests/dev_server.rs'), 'utf8');
    const readThePage = serverTests
      .split('#[test]')
      .slice(1)
      .map((text) => text.slice(0, text.indexOf('\n}')))
      .filter((body) => body.includes('read_packaged('))
      .map((body) => body.match(/fn (\w+)\(/)![1]);
    const commandsOf = (job: string) => jobs[job].steps.map((candidate) => candidate.run ?? '').join('\n');
    const leftOut = [...commandsOf('rust-tests').matchAll(/--skip (\S+)/g)].map(([, name]) => name);
    expect(readThePage.length).toBeGreaterThan(0);
    expect(leftOut.toSorted()).toEqual(readThePage.toSorted());
    expect(commandsOf('rust-dist-tests')).toMatch(/cargo test -p aac-xtask --locked --test dev_server$/m);
  });

  test('the workspace tests can bundle the scenes of the page they stage', () => {
    const stager = fs.readFileSync(path.join(repoRoot, 'crates/aac-xtask/src/ui.rs'), 'utf8');
    const steps = jobs['rust-tests'].steps;
    const tooling = steps.findIndex((candidate) => candidate.uses === './.github/actions/setup-js');
    const workspaceTests = steps.findIndex((candidate) => candidate.run?.includes('cargo test --workspace'));
    expect(stager).toContain('Command::new("bun")');
    expect(tooling).toBeGreaterThanOrEqual(0);
    expect(workspaceTests).toBeGreaterThan(tooling);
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

  test('installs every program the dashboard tests call before the copied build is validated', () => {
    const validation = fs.readFileSync(path.join(repoRoot, 'crates/aac-xtask/src/ui.rs'), 'utf8');
    const [, list] = validation.match(/const TEST_PROGRAMS[^=]*= &\[([^;]*)\];/)!;
    const packages = Object.fromEntries(
      [...list.matchAll(/\("([^"]+)", "([^"]+)"\)/g)].map(([, program, name]) => [program, name])
    );
    expect(Object.keys(packages)).toContain('glslangValidator');
    const testSources = ['web-dashboard/tests', 'scripts/hologram/metal'].flatMap((folder) =>
      fs
        .readdirSync(path.join(repoRoot, folder))
        .filter((name) => name.endsWith('.mjs'))
        .map((name) => fs.readFileSync(path.join(repoRoot, folder, name), 'utf8'))
    );
    const called = Object.keys(packages).filter((program) =>
      testSources.some((text) => text.includes(`'${program}'`))
    );
    expect(called).toEqual(Object.keys(packages));

    const steps = jobs['copied-dist'].steps.map((candidate) => candidate.run ?? '');
    const install = steps.findIndex((entry) => entry.includes('apt-get install'));
    const validate = steps.findIndex((entry) => entry.includes('scripts/test-copied-dist.sh'));
    expect(install).toBeGreaterThan(-1);
    expect(validate).toBeGreaterThan(install);
    const installed = new Map(
      steps[install].split(/\s+/).map((word) => word.split('=') as [string, string | undefined])
    );
    for (const program of called) {
      expect([...installed.keys()], `${program} for the dashboard tests`).toContain(packages[program]);
    }
    for (const compiler of ['glslang-tools', 'spirv-cross', 'spirv-tools']) {
      expect(installed.get(compiler), `${compiler} decides the counted shader operations`).toMatch(/^\d/);
    }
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

  test('bounded subprocess helper reports command, status, signal and stderr and reaps nested helpers on timeout', async () => {
    await expect(
      runChecked('bash', ['-c', 'echo boom-stderr >&2; exit 7'], { label: 'failing-probe' })
    ).rejects.toThrow(/command=failing-probe.*status=7.*signal=null.*stderr=boom-stderr/);

    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-timeout-tree-'));
    const parentPidFile = path.join(dir, 'parent.pid');
    const nestedPidFile = path.join(dir, 'nested.pid');
    let nestedPid = 0;
    try {
      await expect(
        runChecked(
          'bash',
          [
            '-c',
            'echo $$ > "$PARENT_PID_FILE"; echo slow-stderr >&2; sh -c \'echo $$ > "$NESTED_PID_FILE"; exec sleep 30\'; echo after',
          ],
          {
            env: {
              PATH: process.env.PATH ?? '',
              PARENT_PID_FILE: parentPidFile,
              NESTED_PID_FILE: nestedPidFile,
            },
            timeoutMs: 350,
            label: 'timeout-probe',
          }
        )
      ).rejects.toThrow(/command=timeout-probe.*status=null.*signal=SIGKILL.*stderr=slow-stderr/);

      const parentPid = Number(fs.readFileSync(parentPidFile, 'utf8').trim());
      nestedPid = Number(fs.readFileSync(nestedPidFile, 'utf8').trim());
      expect(parentPid).toBeGreaterThan(0);
      expect(nestedPid).toBeGreaterThan(0);
      expect(nestedPid).not.toBe(parentPid);

      let nestedAlive = false;
      try {
        process.kill(nestedPid, 0);
        nestedAlive = true;
      } catch (err) {
        expect((err as NodeJS.ErrnoException).code).toBe('ESRCH');
      }
      expect(nestedAlive, `nested sleeper pid ${nestedPid} must be gone when runChecked returns`).toBe(false);
    } finally {
      if (nestedPid > 0) {
        try {
          process.kill(nestedPid, 'SIGKILL');
        } catch {}
      }
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  test('each subprocess deadline and its cleanup finish inside the test timeout', () => {
    expect(SUBPROCESS_TIMEOUT_MS + STREAM_CLOSE_TIMEOUT_MS + PROCESS_GROUP_REAP_TIMEOUT_MS).toBeLessThan(
      TEST_TIMEOUT_MS
    );
  });

  test('a test that times out has its run and every nested helper killed by the cleanup hooks', async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-timed-out-suite-'));
    const nestedPidFile = path.join(dir, 'nested.pid');
    const groupPidFile = path.join(dir, 'group.pid');
    const helperModule = path.join(import.meta.dir, 'bounded-subprocess.ts');
    let nestedPid = 0;
    try {
      fs.writeFileSync(
        path.join(dir, 'times-out.test.ts'),
        [
          "import { test } from 'bun:test';",
          `import { installProcessGroupCleanup, runChecked } from ${JSON.stringify(helperModule)};`,
          'installProcessGroupCleanup();',
          "test('hangs past its own timeout', async () => {",
          "  await runChecked('bash', ['-c', 'echo $$ > \"$GROUP_PID_FILE\"; sh -c \\'echo $$ > \"$NESTED_PID_FILE\"; exec sleep 30\\'; echo after'], {",
          "    env: { PATH: process.env.PATH ?? '', NESTED_PID_FILE: process.env.NESTED_PID_FILE ?? '', GROUP_PID_FILE: process.env.GROUP_PID_FILE ?? '' },",
          '    timeoutMs: 60_000,',
          "    label: 'timed-out-probe',",
          '  });',
          '}, 700);',
          '',
        ].join('\n')
      );
      const child = await runChecked(process.execPath, ['test', './times-out.test.ts'], {
        cwd: dir,
        env: { PATH: process.env.PATH ?? '', NESTED_PID_FILE: nestedPidFile, GROUP_PID_FILE: groupPidFile },
        allowFailure: true,
        label: 'timed-out-suite',
      });
      const output = `${child.stdout}\n${child.stderr}`;
      if (fs.existsSync(nestedPidFile)) {
        nestedPid = Number(fs.readFileSync(nestedPidFile, 'utf8').trim());
      }
      expect(child.status, output).not.toBe(0);
      expect(output).toContain('timed out after 700ms');
      expect(output).toContain('still running; killed them');
      expect(nestedPid, output).toBeGreaterThan(0);

      const goneDeadline = Date.now() + PROCESS_GROUP_REAP_TIMEOUT_MS;
      let nestedAlive = true;
      while (nestedAlive && Date.now() < goneDeadline) {
        try {
          process.kill(nestedPid, 0);
          await new Promise((resolve) => setTimeout(resolve, 10));
        } catch (err) {
          expect((err as NodeJS.ErrnoException).code).toBe('ESRCH');
          nestedAlive = false;
        }
      }
      expect(nestedAlive, `nested sleeper pid ${nestedPid} must be gone after the timed-out suite`).toBe(false);
    } finally {
      const recordedPid = (file: string) =>
        fs.existsSync(file) ? Number(fs.readFileSync(file, 'utf8').trim()) || 0 : 0;
      const groupPid = recordedPid(groupPidFile);
      const sleeperPid = nestedPid || recordedPid(nestedPidFile);
      if (groupPid > 0) {
        try {
          process.kill(-groupPid, 'SIGKILL');
        } catch {}
      }
      if (sleeperPid > 0) {
        try {
          process.kill(sleeperPid, 'SIGKILL');
        } catch {}
      }
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  test('a run settles soon after its command exits even when a helper outside its group holds the output pipe', async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-held-pipe-'));
    const escapedPidFile = path.join(dir, 'escaped.pid');
    let escapedPid = 0;
    try {
      const run = runChecked(
        'bash',
        [
          '-c',
          'perl -MPOSIX -e \'$| = 1; POSIX::setsid(); open(my $f, ">", $ENV{ESCAPED_PID_FILE}) or die; print $f $$; close $f; print "held\\n"; exec "sleep", "30"\' & for i in $(seq 500); do [ -s "$ESCAPED_PID_FILE" ] && break; sleep 0.01; done; [ -s "$ESCAPED_PID_FILE" ] || { echo "helper never escaped its group" >&2; exit 1; }; echo started',
        ],
        {
          env: { PATH: process.env.PATH ?? '', ESCAPED_PID_FILE: escapedPidFile },
          label: 'held-pipe-probe',
        }
      );
      const outcome = run.then(
        (result) => ({ result, error: undefined as Error | undefined }),
        (error: Error) => ({ result: undefined, error })
      );
      const pidDeadline = Date.now() + 5_000;
      while (!fs.existsSync(escapedPidFile) || fs.readFileSync(escapedPidFile, 'utf8').trim() === '') {
        if (Date.now() >= pidDeadline) {
          throw new Error(`held-pipe-probe never wrote ${escapedPidFile} within 5000ms`);
        }
        await new Promise((resolve) => setTimeout(resolve, 10));
      }
      const escapedAt = Date.now();
      escapedPid = Number(fs.readFileSync(escapedPidFile, 'utf8').trim());
      expect(escapedPid).toBeGreaterThan(0);

      const { result, error } = await outcome;
      const elapsed = Date.now() - escapedAt;
      expect(error).toBeUndefined();
      expect(result?.stdout).toContain('started');
      expect(result?.stdout).toContain('held');
      expect(() => process.kill(escapedPid, 0)).not.toThrow();
      expect(elapsed).toBeLessThan(STREAM_CLOSE_TIMEOUT_MS + PROCESS_GROUP_REAP_TIMEOUT_MS);
    } finally {
      if (escapedPid > 0) {
        try {
          process.kill(escapedPid, 'SIGKILL');
        } catch {}
      }
      fs.rmSync(dir, { recursive: true, force: true });
    }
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

  test('catches the real d5e287af5 Compose image rename on push and PR pinned base SHA, and accepts a breaking marker', async () => {
    const { oldCompose, newCompose } = await historicalComposeBlobs();
    expect(contractStep.env?.PR_BASE_SHA).toBe('${{ github.event.pull_request.base.sha }}');
    expect(contractStep.env?.PUSH_CREATED).toBe('${{ github.event.created }}');

    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-compose-rename-'));
    try {
      await initGitRepo(root);
      const baseSha = await commitFile(root, 'docker/compose.yaml', oldCompose, 'chore: base compose');
      await commitFile(root, 'docker/compose.yaml', newCompose, 'feat: rename product and refine account dashboard');

      const pushCheck = await runGuardStep(
        contractStep.run!,
        root,
        { EVENT_NAME: 'push', PUSH_BEFORE: baseSha, PUSH_CREATED: 'false' },
        'compose-guard:push-rename'
      );
      expect(pushCheck.status, pushCheck.detail).toBe(0);
      expect(pushCheck.outputs.breaking).toBe('1');
      expect(pushCheck.outputs.base).toBe(baseSha);
      expect(pushCheck.stdout).toContain("'ghcr.io/kaitranntt/ccs' -> 'ai-account-center'");

      const pushMarker = await runGuardStep(
        markerStep.run!,
        root,
        { BASE: pushCheck.outputs.base, EVENT_NAME: 'push', PUSH_BEFORE: baseSha },
        'compose-guard:push-marker-unmarked'
      );
      expect(pushMarker.status, pushMarker.detail).toBe(1);

      const prCheck = await runGuardStep(
        contractStep.run!,
        root,
        { EVENT_NAME: 'pull_request', PR_BASE_SHA: baseSha, BASE_REF: 'main' },
        'compose-guard:pr-rename'
      );
      expect(prCheck.status, prCheck.detail).toBe(0);
      expect(prCheck.outputs.breaking).toBe('1');
      expect(prCheck.outputs.base).toBe(baseSha);

      const prMarker = await runGuardStep(
        markerStep.run!,
        root,
        { BASE: prCheck.outputs.base, EVENT_NAME: 'pull_request', PR_BASE_SHA: baseSha, BASE_REF: 'main' },
        'compose-guard:pr-marker-unmarked'
      );
      expect(prMarker.status, prMarker.detail).toBe(1);

      await runChecked('git', ['commit', '--amend', '-m', 'feat!: rename product and refine account dashboard'], {
        cwd: root,
      });
      const marked = await runGuardStep(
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

  test('fails with the missing SHA when a non-zero base commit is unavailable locally and cannot be fetched', async () => {
    const { newCompose } = await historicalComposeBlobs();
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-compose-missing-'));
    try {
      const origin = path.join(root, 'origin.git');
      const work = path.join(root, 'work');
      fs.mkdirSync(origin);
      fs.mkdirSync(work);
      await runChecked('git', ['init', '--bare'], { cwd: origin });
      await initGitRepo(work);
      await commitFile(work, 'docker/compose.yaml', newCompose, 'feat: rename product and refine account dashboard');
      await runChecked('git', ['remote', 'add', 'origin', origin], { cwd: work });

      const missing = await runGuardStep(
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

  test('fails with the full base SHA when the base commit and root tree exist but its docker subtree object is unreadable', async () => {
    const { oldCompose, newCompose } = await historicalComposeBlobs();
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-compose-unreadable-subtree-'));
    try {
      await initGitRepo(root);
      const baseSha = await commitFile(root, 'docker/compose.yaml', oldCompose, 'chore: base compose');
      await commitFile(root, 'docker/compose.yaml', newCompose, 'feat: rename product and refine account dashboard');

      const dockerTreeOid = (await runChecked('git', ['rev-parse', `${baseSha}:docker`], { cwd: root })).stdout.trim();
      const looseObject = path.join(root, '.git', 'objects', dockerTreeOid.slice(0, 2), dockerTreeOid.slice(2));
      fs.rmSync(looseObject, { force: true });

      expect(
        (await runChecked('git', ['cat-file', '-e', `${baseSha}^{commit}`], { cwd: root, allowFailure: true })).status
      ).toBe(0);
      expect(
        (await runChecked('git', ['cat-file', '-e', `${baseSha}^{tree}`], { cwd: root, allowFailure: true })).status
      ).toBe(0);
      expect(
        (await runChecked('git', ['cat-file', '-e', dockerTreeOid], { cwd: root, allowFailure: true })).status
      ).not.toBe(0);

      const unreadable = await runGuardStep(
        contractStep.run!,
        root,
        { EVENT_NAME: 'push', PUSH_BEFORE: baseSha, PUSH_CREATED: 'false' },
        'compose-guard:unreadable-subtree'
      );
      expect(unreadable.status, unreadable.detail).not.toBe(0);
      expect(`${unreadable.stdout}\n${unreadable.stderr}`).toContain(baseSha);
      expect(unreadable.outputs.breaking).not.toBe('0');
    } finally {
      fs.rmSync(root, { recursive: true, force: true });
    }
  });

  test('recovers a missing non-zero base commit through read-only fetch and still flags the breaking rename', async () => {
    const { oldCompose, newCompose } = await historicalComposeBlobs();
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-compose-fetch-'));
    try {
      const origin = path.join(root, 'origin.git');
      const seed = path.join(root, 'seed');
      const work = path.join(root, 'work');
      fs.mkdirSync(origin);
      fs.mkdirSync(seed);
      fs.mkdirSync(work);
      await runChecked('git', ['init', '--bare'], { cwd: origin });
      await runChecked('git', ['config', 'uploadpack.allowAnySHA1InWant', 'true'], { cwd: origin });

      await initGitRepo(seed);
      const ancestor = await commitFile(seed, 'README.md', 'seed\n', 'chore: root');
      const oldSha = await commitFile(seed, 'docker/compose.yaml', oldCompose, 'chore: old compose');
      await runChecked('git', ['remote', 'add', 'origin', origin], { cwd: seed });
      await runChecked('git', ['push', 'origin', `${oldSha}:refs/keep/rewritten`], { cwd: seed });
      await runChecked('git', ['reset', '--hard', ancestor], { cwd: seed });
      await commitFile(seed, 'docker/compose.yaml', newCompose, 'feat: rename product and refine account dashboard');
      await runChecked('git', ['push', 'origin', 'HEAD:refs/heads/main'], { cwd: seed });

      await initGitRepo(work);
      await runChecked('git', ['remote', 'add', 'origin', origin], { cwd: work });
      await runChecked('git', ['fetch', '--no-tags', 'origin', 'refs/heads/main'], { cwd: work });
      await runChecked('git', ['checkout', '--detach', 'FETCH_HEAD'], { cwd: work });
      expect(
        (await runChecked('git', ['cat-file', '-e', `${oldSha}^{commit}`], { cwd: work, allowFailure: true })).status
      ).not.toBe(0);

      const recovered = await runGuardStep(
        contractStep.run!,
        work,
        { EVENT_NAME: 'push', PUSH_BEFORE: oldSha, PUSH_CREATED: 'false' },
        'compose-guard:recover-base'
      );
      expect(recovered.status, recovered.detail).toBe(0);
      expect(recovered.outputs.breaking).toBe('1');
      expect(recovered.outputs.base).toBe(oldSha);

      const marker = await runGuardStep(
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

  test('treats Compose as newly added only when the base commit is proven to lack it or the push reports ref creation', async () => {
    const { newCompose } = await historicalComposeBlobs();
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-compose-new-'));
    try {
      await initGitRepo(root);
      const withoutCompose = await commitFile(root, 'README.md', 'initial\n', 'chore: init');
      await commitFile(root, 'docker/compose.yaml', newCompose, 'feat: add compose');

      const newlyAdded = await runGuardStep(
        contractStep.run!,
        root,
        { EVENT_NAME: 'push', PUSH_BEFORE: withoutCompose, PUSH_CREATED: 'false' },
        'compose-guard:new-file'
      );
      expect(newlyAdded.status, newlyAdded.detail).toBe(0);
      expect(newlyAdded.outputs.breaking).toBe('0');

      const createdRef = await runGuardStep(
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
    ['the status readers checks', 'bun run status:check'],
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
    ['the clock-ahead check', 'scripts/github/clock-ahead'],
  ];

  test.each(required)('main runs %s', (_label, command) => {
    expect(everything).toContain(command);
  });

  test('both release-check crate checks use the isolated cache restored before them', () => {
    const job = jobs['store-check'];
    const steps = job.steps;
    const names = steps.map((candidate) => candidate.name);
    const cacheAt = names.indexOf('Restore the release check libraries');
    expect(cacheAt).toBeGreaterThan(-1);
    const cache = steps[cacheAt];
    expect(String(cache.uses)).toStartWith('actions/cache/restore@');
    expect(cache).not.toHaveProperty('if');
    expect(cache).not.toHaveProperty('continue-on-error');
    const settings = cache.with as Record<string, unknown>;
    expect(Object.keys(settings).sort()).toEqual(['key', 'lookup-only', 'path', 'restore-keys']);
    expect(
      String(settings.path)
        .split('\n')
        .map((line) => line.trim())
        .filter(Boolean)
    ).toEqual([
      '~/.cargo/registry/index',
      '~/.cargo/registry/cache',
      '~/.cargo/git/db',
      'target/release-check',
    ]);
    const key = String(settings.key).match(
      /^\$\{\{ runner\.os \}\}-release-check-v2-\$\{\{ hashFiles\(([^)]*)\) \}\}$/
    );
    expect(key).not.toBeNull();
    const inputs = (key?.[1] ?? '').split(',').map((input) => input.trim().replace(/^'(.*)'$/, '$1'));
    expect(inputs.sort()).toEqual(
      [
        'Cargo.lock',
        'Cargo.toml',
        'crates/*/Cargo.toml',
        'crates/aac-status/rust-toolchain.toml',
        'crates/aac-store/rust-toolchain.toml',
        'rust-toolchain.toml',
        'scripts/release-check.toml',
      ].sort()
    );
    const saveAt = names.indexOf('Save the release check cache');
    expect(saveAt).toBeGreaterThan(cacheAt);
    expect(steps[saveAt].with?.path).toBe(settings.path);
    for (const crate of ['store', 'status']) {
      const checks = steps.flatMap((candidate, at) =>
        typeof candidate.run === 'string' && candidate.run.includes(`${crate}:check`) ? [at] : []
      );
      expect(checks.length).toBeGreaterThan(0);
      for (const check of checks) {
        expect(check).toBeGreaterThan(cacheAt);
        expect(check).toBeLessThan(saveAt);
        expect(steps[check].if).toBe("${{ needs.landed.outputs.proven != 'true' }}");
        expect(steps[check]).not.toHaveProperty('continue-on-error');
      }
    }
  });

  test('the clock-ahead check asks four halves beside each other and keeps each answer', () => {
    const job = jobs['clock-ahead'];
    expect(job['runs-on']).toBe('ubuntu-latest');
    expect(job.strategy?.matrix).toEqual({
      include: [
        { name: 'workspace 1/2', slug: 'workspace-1', part: 'workspace', worker: '1/2' },
        { name: 'workspace 2/2', slug: 'workspace-2', part: 'workspace', worker: '2/2' },
        { name: 'scanner', slug: 'scanner', part: 'scanner', worker: '1/1' },
        { name: 'js', slug: 'js', part: 'js', worker: '1/1' },
      ],
    });
    expect(job.name).toBe('clock-ahead (${{ matrix.name }})');
    expect(job.steps.filter((candidate) => candidate.uses === './.github/actions/built-dist')).toEqual([]);
    expect(commandsOf(job)).toContain(
      'bash scripts/github/clock-ahead --part ${{ matrix.part }} --worker ${{ matrix.worker }}'
    );
    const keep = job.steps.find((candidate) => candidate.name === 'Keep the answer');
    expect(String(keep?.uses)).toStartWith('actions/upload-artifact@');
    expect(keep?.with?.path).toBe('clock-ahead-${{ matrix.slug }}.json');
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

  test('the sign-in, app update and scanner tests run on a Mac and gate the result', () => {
    const mac = jobs['mac-tests'];
    expect(mac['runs-on']).toBe('macos-latest');
    expect(jobs['ci-gate'].needs).toContain('mac-tests');
    expect(commandsOf(mac).split('\n').map((line) => line.trim()).filter(Boolean)).toEqual(
      macLimited,
    );
  });

  test('every step of the Mac job ends by a limit of its own, and the job can give each one its own', () => {
    const mac = jobs['mac-tests'];
    const jobLimit = mac['timeout-minutes'] ?? 0;
    expect(jobLimit).toBeGreaterThan(0);
    let asked = 0;
    for (const candidate of mac.steps) {
      if (!candidate.run) continue;
      const limit = candidate['timeout-minutes'] ?? 0;
      expect(limit, candidate.name).toBeGreaterThan(0);
      expect(limit, candidate.name).toBeLessThanOrEqual(jobLimit);
      asked += limit;
    }
    expect(asked, 'the job limit can meet every step at once').toBeLessThanOrEqual(jobLimit);
    expect(commandsOf(mac)).not.toContain('test-limit.py');
  });

  test('a Mac step that ends at its limit leaves the steps after it to run', () => {
    const steps = jobs['mac-tests'].steps.filter((candidate) => candidate.run);
    expect(steps.length).toBeGreaterThan(1);
    for (const candidate of steps.slice(1)) {
      expect(candidate.if, candidate.name).toBe('${{ !cancelled() }}');
    }
  });

  test('the Mac job runs in the land check and its rehearsal, never on main or a pull request', () => {
    const runsOn = (eventName: string, ref: string, author = '') =>
      truthy(
        evalActionsExpr(String(jobs[preLandJob].if), {
          'github.event_name': eventName,
          'github.ref': ref,
          'github.event.pull_request.author_association': author,
        })
      );
    expect(runsOn('workflow_dispatch', 'refs/heads/ci/any-name'), 'the land check').toBe(true);
    expect(runsOn('workflow_dispatch', 'refs/heads/main'), 'a dispatch on main').toBe(true);
    expect(runsOn('push', 'refs/heads/lane/fu-any-name-0a1b2c3d'), 'the rehearsal').toBe(true);
    expect(runsOn('push', 'refs/heads/main'), 'the push to main').toBe(false);
    for (const author of ['OWNER', 'MEMBER', 'COLLABORATOR', 'CONTRIBUTOR', 'NONE']) {
      expect(runsOn('pull_request', 'refs/pull/42/merge', author), `a pull request by ${author}`).toBe(false);
    }
  });

  test('the Windows scanner and Store jobs pin their commands and shards', () => {
    expect(commandsOf(jobs['windows-store-tests'])).toContain(
      'cargo test --locked -p aac-store --lib --bins --tests --examples --no-fail-fast'
    );
    const native = jobs['windows-native-tests'];
    expect(computersOf(native, landCheck).map((computer) => computer['matrix.shard'])).toEqual(['scanners', 'agy-paging']);
    const commands = commandsOf(native);
    expect(commands).toContain('if [ "${{ matrix.shard }}" = "agy-paging" ]; then');
    expect(commands).toContain(
      'cargo test --locked --manifest-path native/aac-usage/Cargo.toml --no-fail-fast --test agy_paging'
    );
    expect(commands).toContain('tests+=(--test "$name")');
    expect(commands).toContain(
      'cargo test --locked --manifest-path native/aac-usage/Cargo.toml --no-fail-fast --lib "${tests[@]}"'
    );
  });
});

type Situation = {
  event: 'push' | 'workflow_dispatch' | 'pull_request';
  ref: string;
  proven: 'true' | 'false';
  cacheHit: 'true' | 'false';
};

const mainWithBothMarks: Situation = { event: 'push', ref: 'refs/heads/main', proven: 'true', cacheHit: 'true' };
const mainWithoutMarks: Situation = { event: 'push', ref: 'refs/heads/main', proven: 'false', cacheHit: 'true' };
const landCheck: Situation = { event: 'workflow_dispatch', ref: 'refs/heads/ci/x', proven: 'false', cacheHit: 'true' };
const ownPullRequest: Situation = { event: 'pull_request', ref: 'refs/pull/1/merge', proven: 'false', cacheHit: 'true' };

function computersOf(job: Job, situation: Situation): Record<string, string>[] {
  const [axis, ...others] = Object.entries(job.strategy?.matrix ?? {});
  expect(others).toEqual([]);
  if (!axis) return [{}];
  const [name, listed] = axis;
  const values =
    typeof listed === 'string'
      ? (evalActionsTemplate(listed, { 'needs.landed.outputs.proven': situation.proven }) as (string | number)[])
      : listed;
  return values.map((value) => ({ [`matrix.${name}`]: String(value) }));
}

function stepsThatRun(job: Job, situation: Situation, computer: Record<string, string>): Step[] {
  const context: ExprContext = {
    ...computer,
    'github.event_name': situation.event,
    'github.ref': situation.ref,
    'github.event.pull_request.author_association': situation.event === 'pull_request' ? 'OWNER' : '',
    'needs.landed.outputs.proven': situation.proven,
    'steps.cache.outputs.cache-hit': situation.cacheHit,
    'success()': true,
    'failure()': false,
    'cancelled()': false,
    'always()': true,
  };
  if (job.if && !truthy(evalActionsExpr(job.if, context))) return [];
  return job.steps.filter((candidate) => {
    const runs = candidate.if === undefined || truthy(evalActionsTemplate(candidate.if, context));
    if (candidate.id) context[`steps.${candidate.id}.outcome`] = runs ? 'success' : 'skipped';
    return runs;
  });
}

function skippedSteps(situation: Situation): string[] {
  return sourceJobs.flatMap(([name, job]) =>
    computersOf(job, situation).flatMap((computer) => {
      const running = stepsThatRun(job, situation, computer);
      return job.steps
        .filter((candidate) => !running.includes(candidate))
        .map((candidate) => [name, ...Object.values(computer), candidate.name].join(' / '));
    })
  );
}

function commandsThatRun(situation: Situation): Record<string, string[]> {
  return Object.fromEntries(
    sourceJobs.flatMap(([name, job]) =>
      computersOf(job, situation).flatMap((computer) => {
        const commands = stepsThatRun(job, situation, computer)
          .flatMap((candidate) => (candidate.run ?? '').split('\n'))
          .map((line) => line.trim())
          .filter((line) => /\b(?:cargo|bun)\b/.test(line));
        return commands.length > 0 ? [[[name, ...Object.values(computer)].join(' '), commands]] : [];
      })
    )
  );
}

const cacheKeeping = sourceJobs.flatMap(([name, job]) =>
  computersOf(job, landCheck).flatMap((computer) =>
    job.steps
      .filter((candidate) => /^(?:Leave only the libraries for|Save) the /.test(candidate.name ?? ''))
      .map((candidate) => [name, ...Object.values(computer), candidate.name].join(' / '))
  )
);

describe('what the push to main repeats', () => {
  test('a commit without both marks gets every step of every job, wherever it is checked', () => {
    expect(cacheKeeping.length).toBeGreaterThan(0);
    const macSteps = jobs[preLandJob].steps.map((candidate) => `${preLandJob} / ${candidate.name}`);
    expect(skippedSteps(landCheck)).toEqual(cacheKeeping);
    expect(skippedSteps(mainWithoutMarks)).toEqual([...cacheKeeping, ...macSteps]);
    expect(skippedSteps(ownPullRequest)).toEqual([...cacheKeeping, ...macSteps]);
  });

  test('a commit with both marks and kept libraries runs no build and no test again', () => {
    expect(commandsThatRun(mainWithBothMarks)).toEqual({});
    const jobsThatRun = sourceJobs
      .filter(([, job]) => computersOf(job, mainWithBothMarks).some((computer) => stepsThatRun(job, mainWithBothMarks, computer).length > 0))
      .map(([name]) => name);
    expect(jobsThatRun).toEqual([
      'landed',
      'build',
      'rust-tests',
      'rust-memory',
      'rust-native',
      'store-check',
      'windows-tests',
      'windows-native-tests',
    ]);
  });

  test('a commit with both marks and kept libraries only looks at each cache once, and sets no tool up', () => {
    for (const [name, job] of sourceJobs) {
      const ran = computersOf(job, mainWithBothMarks)
        .map((computer) => stepsThatRun(job, mainWithBothMarks, computer))
        .filter((steps) => steps.length > 0)
        .map((steps) => steps.map((candidate) => candidate.uses?.split('@')[0] ?? `the commands of ${candidate.name}`));
      if (ran.length === 0) continue;
      const second = name === 'landed' ? './.github/actions/land-marks' : 'actions/cache/restore';
      expect(ran, name).toEqual([['actions/checkout', second]]);
      if (name !== 'landed') {
        expect(job.steps[1].with!['lookup-only'], name).toBe("${{ needs.landed.outputs.proven == 'true' }}");
      }
    }
  });

  test('a computer that compiles has set up every tool first', () => {
    const isSetup = (candidate: Step) => /^(?:Setup|Install) /.test(candidate.name ?? '');
    for (const situation of [landCheck, { ...mainWithBothMarks, cacheHit: 'false' as const }]) {
      for (const [name, job] of sourceJobs.filter(([, candidate]) => candidate.steps.some(({ id }) => id === 'compile'))) {
        for (const computer of computersOf(job, situation)) {
          const ran = stepsThatRun(job, situation, computer);
          const compile = ran.findIndex((candidate) => candidate.id === 'compile');
          expect(compile, name).toBeGreaterThan(0);
          expect(ran.slice(0, compile).filter(isSetup), name).toEqual(job.steps.filter(isSetup));
        }
      }
    }
  });

  test('a commit with both marks whose libraries are not kept yet only compiles them, once for each cache', () => {
    const commands = commandsThatRun({ ...mainWithBothMarks, cacheHit: 'false' });
    expect(Object.keys(commands)).toEqual([
      'build',
      'rust-tests 1',
      'rust-memory',
      'rust-native',
      'store-check',
      'windows-tests 1',
      'windows-native-tests scanners',
    ]);
    const all = Object.values(commands).flat();
    for (const command of all) {
      if (!/\bcargo test\b/.test(command)) continue;
      expect(command, 'only compiles').toContain('--no-run');
    }
    expect(all.filter((command) => /\bbun\b/.test(command))).toEqual(['bun run build:all']);
  });

  test('the libraries are kept only by main, only when they were missing, and without our own results', () => {
    const missing = { ...mainWithoutMarks, cacheHit: 'false' } as const;
    const keeps = (situation: Situation) =>
      sourceJobs.flatMap(([name, job]) =>
        computersOf(job, situation).flatMap((computer) =>
          stepsThatRun(job, situation, computer).some((candidate) => candidate.uses?.startsWith('actions/cache/save@'))
            ? [name]
            : []
        )
      );
    const keepers = ['build', 'rust-tests', 'rust-memory', 'rust-native', 'store-check', 'windows-tests', 'windows-native-tests'];
    expect(keeps(missing)).toEqual(keepers);
    expect(keeps({ ...mainWithBothMarks, cacheHit: 'false' })).toEqual(keepers);
    for (const situation of [mainWithoutMarks, mainWithBothMarks, landCheck, ownPullRequest]) {
      expect(keeps(situation)).toEqual([]);
    }
    expect(keeps({ ...landCheck, cacheHit: 'false' })).toEqual([]);
    expect(keeps({ ...ownPullRequest, cacheHit: 'false' })).toEqual([]);

    const pathsOf = new Map<string, unknown>();
    for (const [name, job] of sourceJobs) {
      expect(JSON.stringify(job.steps.map((candidate) => candidate.with ?? {})), name).not.toContain('run_id');
      const restores = job.steps.filter((candidate) => candidate.uses?.startsWith('actions/cache/restore@'));
      expect(restores.length, name).toBeLessThan(2);
      for (const restore of restores) {
        const key = String(restore.with!.key);
        const [, prefix] = key.match(/^\$\{\{ runner\.os \}\}-([\w-]+-v\d+)-\$\{\{ hashFiles\(.*'rust-toolchain\.toml'.*\) \}\}$/)!;
        expect(key).toContain("Cargo.lock'");
        expect(key).toContain("Cargo.toml'");
        const holdsOurWorkspace = /^target\b/m.test(String(restore.with!.path));
        expect(key.includes("'crates/*/Cargo.toml'"), `${name} makes a new cache when a crate asks for other features`).toBe(
          holdsOurWorkspace
        );
        expect(restore.with!['restore-keys'], `${name} starts from other libraries only before main`).toBe(
          `\${{ github.ref != 'refs/heads/main' && format('{0}-${prefix}-', runner.os) || '' }}`
        );
        const system = `${job['runs-on']} ${key}`;
        expect(pathsOf.get(system) ?? restore.with!.path, `${name} shares its cache`).toBe(restore.with!.path);
        pathsOf.set(system, restore.with!.path);
        const save = job.steps.find((candidate) => candidate.uses?.startsWith('actions/cache/save@'));
        expect(Boolean(save), name).toBe(keepers.includes(name));
        if (!save) continue;
        expect(save.with).toEqual({ path: restore.with!.path, key: '${{ steps.cache.outputs.cache-primary-key }}' });
        const trim = job.steps.find((candidate) => candidate.id === 'libraries')!;
        for (const line of trim.run!.split('\n').filter(Boolean)) expect(line).toContain('cargo clean --workspace');
      }
    }
  });

  test('only both newest marks, set by GitHub Actions on this commit, prove it', async () => {
    const action = Bun.YAML.parse(
      fs.readFileSync(path.join(repoRoot, '.github/actions/land-marks/action.yml'), 'utf8')
    ) as { outputs: { proven: { value: string } }; runs: { steps: Step[] } };
    expect(action.runs.steps).toHaveLength(1);
    const [look] = action.runs.steps;
    expect(look.env).toEqual({ GH_TOKEN: '${{ github.token }}' });
    expect(action.outputs.proven.value).toBe(`\${{ steps.${look.id}.outputs.proven }}`);

    const bot = { login: 'github-actions[bot]', type: 'Bot' };
    const mark = (context: string, state = 'success', creator: object = bot) => ({ context, state, creator });
    const push = mark('Land gate: Push CI');
    const docs = mark('Land gate: docs parity');
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-land-marks-'));
    const sha = 'b2684dd9ccc0f2e2a2098ba1a70dcd780f234225';
    const ask = async (label: string, answer: unknown, options: { event?: string; ref?: string; exit?: number } = {}) => {
      const answerFile = path.join(directory, 'answer.json');
      const calls = path.join(directory, 'calls.txt');
      const output = path.join(directory, 'output.txt');
      fs.writeFileSync(answerFile, typeof answer === 'string' ? answer : JSON.stringify(answer));
      fs.writeFileSync(calls, '');
      fs.writeFileSync(output, '');
      fs.writeFileSync(
        path.join(directory, 'gh'),
        `#!/bin/sh\necho "$@" >> '${calls}'\ncat '${answerFile}'\nexit ${options.exit ?? 0}\n`,
        { mode: 0o755 }
      );
      const result = await runChecked('bash', ['--noprofile', '--norc', '-eo', 'pipefail', '-c', look.run!], {
        cwd: directory,
        env: {
          PATH: `${directory}:${process.env.PATH ?? ''}`,
          GITHUB_EVENT_NAME: options.event ?? 'push',
          GITHUB_REF: options.ref ?? 'refs/heads/main',
          GITHUB_REPOSITORY: 'sittingmongoose/ai-account-center',
          GITHUB_SHA: sha,
          GITHUB_OUTPUT: output,
        },
        allowFailure: true,
        label,
      });
      expect(result.status, `${label}: ${result.detail}`).toBe(0);
      return { output: fs.readFileSync(output, 'utf8'), calls: fs.readFileSync(calls, 'utf8') };
    };
    try {
      const both = await ask('both marks', [push, docs]);
      expect(both.output).toBe('proven=true\n');
      expect(both.calls).toBe(`api repos/sittingmongoose/ai-account-center/commits/${sha}/statuses?per_page=100\n`);
      expect((await ask('an older failure', [docs, push, mark('Land gate: Push CI', 'failure')])).output).toBe('proven=true\n');

      const person = { login: 'sittingmongoose', type: 'User' };
      const doubts: [string, unknown, Parameters<typeof ask>[2]?][] = [
        ['no marks', []],
        ['only Push CI', [push]],
        ['only docs parity', [docs]],
        ['the newest Push CI mark is a failure', [mark('Land gate: Push CI', 'failure'), push, docs]],
        ['a pending docs mark', [push, mark('Land gate: docs parity', 'pending')]],
        ['a mark set by a person', [push, mark('Land gate: docs parity', 'success', person)]],
        ['another context', [push, mark('land gate docs')]],
        ['GitHub answers an error', { message: 'API rate limit exceeded' }],
        ['GitHub answers nothing', ''],
        ['GitHub refuses', [push, docs], { exit: 1 }],
        ['another branch', [push, docs], { ref: 'refs/heads/ci/x' }],
        ['a dispatch on main', [push, docs], { event: 'workflow_dispatch' }],
        ['a pull request', [push, docs], { event: 'pull_request', ref: 'refs/pull/1/merge' }],
      ];
      for (const [label, answer, options] of doubts) {
        expect((await ask(label, answer, options)).output, label).toBe('proven=false\n');
      }
    } finally {
      fs.rmSync(directory, { recursive: true, force: true });
    }
  });

  test('both workflows ask the same question and hand the answer on', () => {
    const docs = Bun.YAML.parse(fs.readFileSync(path.join(workflowDirectory, 'docs-parity.yml'), 'utf8')) as Workflow;
    for (const landed of [jobs.landed, docs.jobs.landed]) {
      expect(landed.outputs).toEqual({ proven: '${{ steps.marks.outputs.proven }}' });
      expect(landed.steps.map((candidate) => candidate.uses?.split('@')[0])).toEqual([
        'actions/checkout',
        './.github/actions/land-marks',
      ]);
      expect(landed.steps[1].id).toBe('marks');
      for (const candidate of landed.steps) expect(candidate).not.toHaveProperty('continue-on-error');
    }
    const docsRun = (situation: Situation) => stepsThatRun(docs.jobs['docs-parity'], situation, {}).length > 0;
    expect(docsRun(mainWithBothMarks)).toBe(false);
    for (const situation of [mainWithoutMarks, landCheck, ownPullRequest]) expect(docsRun(situation)).toBe(true);
    expect(docs.jobs['docs-parity'].needs).toEqual(['landed']);
  });
});

describe('the commands each job runs', () => {
  const release = '--profile release-check --config ../../scripts/release-check.toml';
  const scanner = 'cargo test --locked --manifest-path native/aac-usage/Cargo.toml';
  const http = 'cargo test -p aac-http --features aac-providers/synthetic-table --locked';
  const testPrograms = '--lib --bins --tests --examples';
  const workspace = `cargo test --workspace --locked ${testPrograms} --no-fail-fast -- --exact`;
  const expected: Record<string, string[]> = {
    validate: ['cargo run --locked -p aac-xtask -- check personal', 'cargo run --locked -p aac-xtask -- check inventory'],
    build: ['bun run build:all'],
    'copied-dist': ['bash scripts/test-copied-dist.sh --part ${{ matrix.part }}/2'],
    test: ['cargo build --locked -p aac-xtask', 'if bun run test:fast; then', 'bun run test:slow'],
    'rust-tests': [`cargo test --workspace --locked ${testPrograms} --no-run`, workspace],
    'rust-feature-tests': [
      'cargo test -p aac-providers --features aac-providers/synthetic-table --locked synthetic_rows_join_the_end_of_each_table',
      'cargo test -p aac-views --features aac-providers/synthetic-table --locked --test home_spec synthetic_provider_reaches_the_registry_and_cards',
      `${http} synthetic_provider_reaches_the_visibility_filter`,
      `${http} synthetic_usage_log_tool_reaches_the_source_rule`,
      'cargo test -p aac-agent --locked --features parity-fixtures',
      'cargo test --workspace --locked --doc --no-fail-fast',
    ],
    'rust-dist-tests': ['cargo test -p aac-xtask --locked --test dev_server'],
    'rust-memory': [
      'cargo test -p aac-http --locked --no-default-features --features memory-twin --lib --no-run',
      'cargo build --release --locked -p aac-agent',
      'cargo test --locked -p aac-agent --test scan_memory --no-run',
      'cargo test -p aac-http --locked --no-default-features --features memory-twin --lib memory_twin_whole_pass -- --ignored --test-threads=1',
      'AAC_AGENT_BENCH_BIN="$GITHUB_WORKSPACE/target/release/aac-agent" cargo test --locked -p aac-agent --test scan_memory -- --ignored --nocapture --test-threads=1',
    ],
    'rust-native': [
      'cargo fmt --all --check',
      'cargo fmt --manifest-path native/aac-usage/Cargo.toml --check',
      'cargo fmt --manifest-path native/aac-cursor-account/Cargo.toml --check',
      'cargo fmt --manifest-path web-dashboard/leptos/Cargo.toml --check',
      `${scanner} --no-run`,
      'cargo test --locked --manifest-path native/aac-cursor-account/Cargo.toml --no-run',
      'cargo test --locked --manifest-path web-dashboard/leptos/Cargo.toml --lib --no-run',
      'cargo clippy --workspace --all-targets --locked -- -D warnings',
      `${scanner} --no-fail-fast`,
      'cargo test --locked --manifest-path native/aac-cursor-account/Cargo.toml --no-fail-fast',
      'cargo test --locked --manifest-path web-dashboard/leptos/Cargo.toml --lib --no-fail-fast',
    ],
    'store-check': [
      ...['store', 'status'].map(
        (name) =>
          `(cd crates/aac-${name} && cargo clippy -p aac-${name} ${release} --all-targets --locked -- -D warnings && cargo test -p aac-${name} ${release} --locked --no-run)`
      ),
      'bun run store:check',
      'bun run status:check',
    ],
    'windows-tests': [
      'cargo test --locked --lib -p aac-http --no-run',
      `cargo test --locked -p aac-files -p aac-store ${testPrograms} --no-run`,
      'cargo build --locked -p aac-xtask',
      'cargo test --locked --lib -p aac-http --no-fail-fast',
      `cargo test --locked -p aac-files ${testPrograms} --no-fail-fast`,
    ],
    'windows-store-tests': [
      'cargo build --locked -p aac-xtask',
      `cargo test --locked -p aac-store ${testPrograms} --no-fail-fast`,
    ],
    'windows-agent-tests': [
      'cargo test --locked -p aac-agent --lib --no-fail-fast',
      'cargo test --locked -p aac-agent --test launch_exec --no-fail-fast',
      'cargo test --locked -p aac-agent --test apps_update --features parity-fixtures --no-fail-fast',
      'cargo test --locked -p aac-files -p aac-store --doc --no-fail-fast',
      'cargo test --locked -p aac-snapshot --no-fail-fast',
    ],
    'windows-native-tests': [
      `${scanner} --no-run`,
      `${scanner} --no-fail-fast --test agy_paging`,
      `${scanner} --no-fail-fast --lib "\${tests[@]}"`,
    ],
    'mac-tests': macLimited,
  };

  test('every job runs exactly its commands, on every computer it uses', () => {
    const ran: Record<string, string[]> = {};
    for (const [name, job] of sourceJobs) {
      for (const computer of computersOf(job, landCheck)) {
        const commands = stepsThatRun(job, landCheck, computer)
          .flatMap((candidate) => (candidate.run ?? '').split('\n'))
          .map((line) => line.trim().replace(/ --skip \S+/g, ''))
          .filter((line) => /\bcargo (?!clean)|\bbun run\b|test-copied-dist/.test(line));
        if (commands.length === 0) continue;
        expect(ran[name] ?? commands, `${name} on ${JSON.stringify(computer)}`).toEqual(commands);
        ran[name] = commands;
      }
    }
    expect(ran).toEqual(expected);
  });

  test('a job in parts has all of its parts, and every one of its test commands takes only its part', () => {
    const inParts = sourceJobs.filter(([, job]) => job.strategy?.matrix?.part);
    expect(inParts.map(([name]) => name)).toEqual(['copied-dist', 'rust-tests', 'windows-tests', 'windows-store-tests']);
    for (const [name, job] of inParts) {
      const parts = computersOf(job, landCheck).map((computer) => computer['matrix.part']);
      expect(parts, name).toEqual(parts.map((_, index) => String(index + 1)));
      expect(job.strategy!['fail-fast'], name).toBe(false);
      const whole = `\${{ matrix.part }}/${parts.length}`;
      const tests = job.steps.filter(
        (candidate) => /cargo test|test-copied-dist/.test(candidate.run ?? '') && candidate.id !== 'compile'
      );
      expect(tests.length, name).toBeGreaterThan(0);
      for (const candidate of tests) {
        const runner = Object.entries(candidate.env ?? {}).find(([key]) => /^CARGO_TARGET_\w+_RUNNER$/.test(key));
        const taken = runner ? runner[1] : candidate.run!.trim();
        expect(taken, `${name}: ${candidate.name}`).toMatch(/aac-xtask test-part |test-copied-dist\.sh --part /);
        expect(taken.endsWith(` ${whole}`), `${name}: ${candidate.name} takes ${whole}`).toBe(true);
        if (!runner) continue;
        expect(candidate.run, `${name}: a documentation test program cannot list its tests`).toMatch(
          / --lib (?:-p aac-http|--bins --tests --examples) /
        );
      }
    }
  });

  test('only the test steps of jobs in parts put a program between cargo and the tests', () => {
    const runners = (at: string, env: Record<string, string> | undefined) =>
      Object.keys(env ?? {})
        .filter((key) => /^CARGO_TARGET_\w+_RUNNER$|^CARGO_BUILD_TARGET$/.test(key))
        .map(() => at);
    const found = [
      ...runners('workflow', (workflow as { env?: Record<string, string> }).env),
      ...Object.entries(jobs).flatMap(([name, job]) => [
        ...runners(name, job.env),
        ...job.steps.flatMap((candidate) => runners(`${name} / ${candidate.name}`, candidate.env)),
      ]),
    ];
    expect(found).toEqual([
      'rust-tests / Test this part of the Rust workspace',
      'windows-tests / Test this part of the aac-http Windows lib suite',
      'windows-tests / Test this part of aac-files on Windows (lib and integration)',
      'windows-store-tests / Test this part of aac-store on Windows',
    ]);
    const actions = path.join(repoRoot, '.github/actions');
    const commands = [
      ...Object.values(jobs).map(commandsOf),
      ...fs.readdirSync(actions).map((name) => fs.readFileSync(path.join(actions, name, 'action.yml'), 'utf8')),
    ];
    for (const command of commands) expect(command).not.toMatch(/_RUNNER\b(?!_)|GITHUB_ENV|target\.[^\n]*runner/);
  });

  test('every job has the time limit its longest run was measured against', () => {
    expect(Object.fromEntries(Object.entries(jobs).map(([name, job]) => [name, job['timeout-minutes']]))).toEqual({
      landed: 5,
      validate: 20,
      build: 45,
      'copied-dist': 30,
      test: 20,
      'rust-tests': 45,
      'clock-ahead': 55,
      'rust-feature-tests': 30,
      'rust-dist-tests': 30,
      'rust-memory': 40,
      'rust-native': 40,
      'store-check': 40,
      'windows-tests': 45,
      'windows-store-tests': 45,
      'mac-tray-checks': 30,
      'windows-tray-checks': 30,
      'windows-agent-tests': 45,
      'windows-native-tests': 45,
      'mac-tests': 55,
      'ci-gate': 5,
    });
  });

  test('every step that runs swift or a pwsh file runs where that file is', () => {
    const folderOf = (job: Job, candidate: Step) =>
      path.join(
        repoRoot,
        workflow.defaults?.run?.['working-directory'] ?? '.',
        job.defaults?.run?.['working-directory'] ?? '.',
        candidate['working-directory'] ?? '.'
      );
    const runs = (line: string) => {
      if (/^swiftc?\b/.test(line)) return 'Package.swift';
      return /\bpwsh\b.*?\s-File\s+(\S+)/.exec(line)?.[1];
    };
    const misplaced: string[] = [];
    for (const [name, job] of Object.entries(jobs)) {
      for (const candidate of job.steps) {
        const folder = folderOf(job, candidate);
        for (const line of (candidate.run ?? '').split('\n').map((each) => each.trim())) {
          const file = runs(line);
          if (file && !fs.existsSync(path.join(folder, file))) {
            misplaced.push(
              `${name} / ${candidate.name} runs "${line}" in ${path.relative(repoRoot, folder) || '.'}, which holds no ${file}`
            );
          }
        }
      }
    }
    expect(misplaced).toEqual([]);
  });
});

describe('ci request workflow policy', () => {
  const requestSource = fs.readFileSync(path.join(workflowDirectory, 'ci-request.yml'), 'utf8');
  const requestWorkflow = Bun.YAML.parse(requestSource) as Workflow;
  const requestJobs = Object.entries(requestWorkflow.jobs);
  const pushDispatchCommand =
    'gh workflow run push-ci.yml --ref "$GITHUB_REF_NAME" --repo "$GITHUB_REPOSITORY"';
  const docsDispatchCommand =
    'gh workflow run docs-parity.yml --ref "$GITHUB_REF_NAME" --repo "$GITHUB_REPOSITORY"';
  const stubRefName = 'ci/example';
  const stubRepository = 'sittingmongoose/ai-account-center';
  const pushDispatchArgs = ['workflow', 'run', 'push-ci.yml', '--ref', stubRefName, '--repo', stubRepository];
  const docsDispatchArgs = ['workflow', 'run', 'docs-parity.yml', '--ref', stubRefName, '--repo', stubRepository];

  const ghCommandLinesOf = (run: string) =>
    run
      .split('\n')
      .map((line) => line.trim())
      .filter((line) => /(^|[\s;&|(!])gh(\s|$)/.test(line));

  const withExtraHelpArgument = (run: string) =>
    run.replace('--repo "$GITHUB_REPOSITORY"; then', '--repo "$GITHUB_REPOSITORY" --help; then');

  const parsedWorkflows = (): [string, Workflow][] =>
    fs
      .readdirSync(workflowDirectory)
      .filter((file) => /\.ya?ml$/.test(file))
      .sort()
      .map((file) => [
        file,
        Bun.YAML.parse(fs.readFileSync(path.join(workflowDirectory, file), 'utf8')) as Workflow,
      ]);

  const continueOnErrorCarriers = (workflows: [string, Workflow][]) => {
    const carriers: string[] = [];
    for (const [file, parsed] of workflows) {
      for (const [name, job] of Object.entries(parsed.jobs)) {
        if ('continue-on-error' in job) carriers.push(`${file}:${name}`);
        (job.steps ?? []).forEach((candidate, index) => {
          if ('continue-on-error' in candidate) carriers.push(`${file}:${name}:steps[${index}]`);
        });
      }
    }
    return carriers;
  };

  type DispatchScenario = { name: string; pushCi: number[]; docs: number[] };
  type DispatchRun = {
    statuses: number[];
    details: string[];
    invocations: string[][];
    summary: string[];
    annotations: string[][];
  };

  const runDispatchSteps = async (
    runs: [string, string],
    scenario: DispatchScenario
  ): Promise<DispatchRun> => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-ci-request-stub-'));
    try {
      const binDirectory = path.join(directory, 'bin');
      fs.mkdirSync(binDirectory);
      fs.writeFileSync(path.join(binDirectory, 'sleep'), '#!/bin/sh\nexit 0\n', { mode: 0o755 });
      const callLog = path.join(directory, 'calls.txt');
      fs.writeFileSync(
        path.join(binDirectory, 'gh'),
        [
          '#!/bin/sh',
          `{ printf 'gh\\037'; for argument in "$@"; do printf '%s\\037' "$argument"; done; printf '\\n'; } >> ${JSON.stringify(callLog)}`,
          'case "$3" in',
          `  push-ci.yml) outcomes='${scenario.pushCi.join(' ')}' ;;`,
          `  docs-parity.yml) outcomes='${scenario.docs.join(' ')}' ;;`,
          '  *) echo "unexpected workflow: $*" >&2; exit 9 ;;',
          'esac',
          'count_file="$GH_STUB_DIR/$3.count"',
          'count=0',
          '[ -f "$count_file" ] && count=$(cat "$count_file")',
          'count=$((count + 1))',
          'printf %s "$count" > "$count_file"',
          'rest=$outcomes',
          'i=1',
          'while [ "$i" -lt "$count" ]; do',
          '  rest=${rest#* }',
          '  i=$((i + 1))',
          'done',
          'code=${rest%% *}',
          '[ -n "$code" ] || code=0',
          'exit "$code"',
          '',
        ].join('\n'),
        { mode: 0o755 }
      );

      const summaryPath = path.join(directory, 'summary.md');
      const env = {
        PATH: `${binDirectory}:${process.env.PATH ?? ''}`,
        GH_TOKEN: 'test-token',
        GITHUB_REF_NAME: stubRefName,
        GITHUB_REPOSITORY: stubRepository,
        GITHUB_STEP_SUMMARY: summaryPath,
        GH_STUB_DIR: directory,
      };
      const statuses: number[] = [];
      const details: string[] = [];
      const annotations: string[][] = [];
      for (const [index, run] of runs.entries()) {
        const result = await runChecked('bash', ['-c', run], {
          cwd: directory,
          env,
          allowFailure: true,
          timeoutMs: 20_000,
          label: `ci-request stub ${scenario.name} dispatch ${index + 1}`,
        });
        statuses.push(result.status);
        details.push(result.detail);
        annotations.push(result.stdout.split('\n').filter((line) => line.startsWith('::')));
      }
      const invocations = fs.existsSync(callLog)
        ? fs
            .readFileSync(callLog, 'utf8')
            .split('\n')
            .filter((line) => line.length > 0)
            .map((line) => line.split('\x1f').slice(1, -1))
        : [];
      const summary = fs.existsSync(summaryPath)
        ? fs.readFileSync(summaryPath, 'utf8').split('\n').filter((line) => line.length > 0)
        : [];
      return { statuses, details, invocations, summary, annotations };
    } finally {
      fs.rmSync(directory, { recursive: true, force: true });
    }
  };

  test('dispatches exactly the Push CI and docs parity workflows on the pushed ref', () => {
    expect(Object.keys(requestWorkflow.on).sort()).toEqual(['push']);
    expect(requestWorkflow.on.push).toEqual({ branches: ['ci/**'] });
    expect(requestWorkflow.permissions).toEqual({ actions: 'write', contents: 'read' });
    expect(requestWorkflow.concurrency).toBeDefined();
    expect(String(requestWorkflow.concurrency!.group)).toContain('github.ref');

    expect(requestJobs).toHaveLength(1);
    expect(requestJobs[0][1]['timeout-minutes']).toBe(5);
    expect(requestJobs[0][1]['runs-on']).toMatch(/^(ubuntu|windows)-latest$/);
    expect(
      requestJobs[0][1].steps.some((candidate) => candidate.uses?.startsWith('actions/checkout@'))
    ).toBe(false);

    const runs = requestJobs[0][1].steps.map((candidate) => candidate.run ?? '');
    expect(runs).toHaveLength(2);
    expect(ghCommandLinesOf(runs[0])).toEqual([`if ${pushDispatchCommand}; then`]);
    expect(ghCommandLinesOf(runs[1])).toEqual([`if ${docsDispatchCommand}; then`]);
    expect(runs.flatMap((run) => run.match(/gh workflow run \S+/g) ?? [])).toEqual([
      'gh workflow run push-ci.yml',
      'gh workflow run docs-parity.yml',
    ]);
    for (const dispatchStep of requestJobs[0][1].steps) {
      expect(dispatchStep.env?.GH_TOKEN).toBe('${{ github.token }}');
    }
    expect(requestSource).not.toContain('secrets.');
  });

  test('an extra argument on either dispatch fails the command check and the recorded invocations', async () => {
    const runs = requestJobs[0][1].steps.map((candidate) => candidate.run ?? '') as [string, string];
    const intended = [`if ${pushDispatchCommand}; then`, `if ${docsDispatchCommand}; then`];
    const intendedArgs = [pushDispatchArgs, docsDispatchArgs];
    for (const index of [0, 1]) {
      const mutated = withExtraHelpArgument(runs[index]);
      expect(mutated).not.toBe(runs[index]);
      expect(ghCommandLinesOf(mutated)).not.toEqual([intended[index]]);
      const mutatedRuns: [string, string] = index === 0 ? [mutated, runs[1]] : [runs[0], mutated];
      const recorded = await runDispatchSteps(mutatedRuns, {
        name: `extra argument on dispatch ${index + 1}`,
        pushCi: [0],
        docs: [0],
      });
      const expectedMutated = intendedArgs.map((args, position) =>
        position === index ? [...args, '--help'] : args
      );
      expect(recorded.invocations).toEqual(expectedMutated);
      expect(recorded.invocations).not.toEqual(intendedArgs);
    }
  });

  test('a failed dispatch cannot fail the personal request run, and the second dispatch still runs', () => {
    const job = requestJobs[0][1] as Job & { permissions?: unknown };
    expect(job['continue-on-error']).toBe(true);
    expect(job.permissions).toBeUndefined();
    expect(job.if).toBeUndefined();
    const [first, second] = job.steps;
    expect(first.if).toBeUndefined();
    expect(second.if).toBe('${{ !cancelled() }}');
    for (const dispatchStep of job.steps) {
      const run = dispatchStep.run ?? '';
      expect(run).toContain('while [ "$attempt" -le 3 ]');
      expect(run).toContain('sleep 5');
      expect(run).toContain('sleep 15');
      expect(run).toContain('$GITHUB_STEP_SUMMARY');
      expect(run).toContain('::warning::');
      expect(run).toContain('::notice::');
      expect(run).not.toContain('sleep 45');
    }
    expect(requestWorkflow.concurrency!['cancel-in-progress']).toBe(false);
  });

  test('no other workflow job or step carries continue-on-error', () => {
    const workflows = parsedWorkflows();
    for (const [file, parsed] of workflows) {
      for (const [name, job] of Object.entries(parsed.jobs)) {
        expect(job['continue-on-error'], `${file}:${name} must be true only on the request job`).not.toBe(
          false
        );
      }
    }
    expect(continueOnErrorCarriers(workflows)).toEqual(['ci-request.yml:request']);
  });

  test('a step-level continue-on-error is caught on the required checks and on the request job', () => {
    const targets: [string, string, 'first' | 'last'][] = [
      ['push-ci.yml', 'ci-gate', 'last'],
      ['docs-parity.yml', 'docs-parity', 'last'],
      ['docs-parity.yml', 'docs-parity-land-gate', 'last'],
      ['ci-request.yml', 'request', 'first'],
    ];
    for (const [file, jobKey, which] of targets) {
      const workflows = parsedWorkflows();
      const job = workflows.find(([candidate]) => candidate === file)![1].jobs[jobKey];
      expect(job, `${file}:${jobKey} must exist`).toBeDefined();
      const index = which === 'first' ? 0 : job.steps.length - 1;
      job.steps[index]['continue-on-error'] = true;
      const added = `${file}:${jobKey}:steps[${index}]`;
      expect(continueOnErrorCarriers(workflows)).toEqual(['ci-request.yml:request', added]);
    }
  });

  test('the dispatch steps retry a stubbed gh failure and report every outcome in both channels', async () => {
    const job = requestJobs[0][1];
    const runs = job.steps.map((candidate) => candidate.run ?? '') as [string, string];
    const repeat = (args: string[], times: number) => Array.from({ length: times }, () => args);
    const scenarios: (DispatchScenario & { expectedSummary: string[]; expectedAnnotations: string[][] })[] = [
      {
        name: 'success',
        pushCi: [0],
        docs: [0],
        expectedSummary: [
          'Push CI dispatch: attempt 1 succeeded',
          'Push CI dispatch: dispatched',
          'Docs parity dispatch: attempt 1 succeeded',
          'Docs parity dispatch: dispatched',
        ],
        expectedAnnotations: [
          ['::notice::Push CI dispatch succeeded on attempt 1'],
          ['::notice::Docs parity dispatch succeeded on attempt 1'],
        ],
      },
      {
        name: 'first call fails then succeeds',
        pushCi: [1, 0],
        docs: [1, 0],
        expectedSummary: [
          'Push CI dispatch: attempt 1 failed',
          'Push CI dispatch: attempt 2 succeeded',
          'Push CI dispatch: dispatched',
          'Docs parity dispatch: attempt 1 failed',
          'Docs parity dispatch: attempt 2 succeeded',
          'Docs parity dispatch: dispatched',
        ],
        expectedAnnotations: [
          ['::warning::Push CI dispatch attempt 1 failed', '::notice::Push CI dispatch succeeded on attempt 2'],
          [
            '::warning::Docs parity dispatch attempt 1 failed',
            '::notice::Docs parity dispatch succeeded on attempt 2',
          ],
        ],
      },
      {
        name: 'all attempts fail',
        pushCi: [1, 1, 1],
        docs: [1, 1, 1],
        expectedSummary: [
          'Push CI dispatch: attempt 1 failed',
          'Push CI dispatch: attempt 2 failed',
          'Push CI dispatch: attempt 3 failed',
          'Push CI dispatch: failed after 3 attempts',
          'Docs parity dispatch: attempt 1 failed',
          'Docs parity dispatch: attempt 2 failed',
          'Docs parity dispatch: attempt 3 failed',
          'Docs parity dispatch: failed after 3 attempts',
        ],
        expectedAnnotations: [
          [
            '::warning::Push CI dispatch attempt 1 failed',
            '::warning::Push CI dispatch attempt 2 failed',
            '::warning::Push CI dispatch attempt 3 failed',
            '::warning::Push CI dispatch failed after 3 attempts',
          ],
          [
            '::warning::Docs parity dispatch attempt 1 failed',
            '::warning::Docs parity dispatch attempt 2 failed',
            '::warning::Docs parity dispatch attempt 3 failed',
            '::warning::Docs parity dispatch failed after 3 attempts',
          ],
        ],
      },
      {
        name: 'push exhausts and docs recovers on the third attempt',
        pushCi: [1, 1, 1],
        docs: [1, 1, 0],
        expectedSummary: [
          'Push CI dispatch: attempt 1 failed',
          'Push CI dispatch: attempt 2 failed',
          'Push CI dispatch: attempt 3 failed',
          'Push CI dispatch: failed after 3 attempts',
          'Docs parity dispatch: attempt 1 failed',
          'Docs parity dispatch: attempt 2 failed',
          'Docs parity dispatch: attempt 3 succeeded',
          'Docs parity dispatch: dispatched',
        ],
        expectedAnnotations: [
          [
            '::warning::Push CI dispatch attempt 1 failed',
            '::warning::Push CI dispatch attempt 2 failed',
            '::warning::Push CI dispatch attempt 3 failed',
            '::warning::Push CI dispatch failed after 3 attempts',
          ],
          [
            '::warning::Docs parity dispatch attempt 1 failed',
            '::warning::Docs parity dispatch attempt 2 failed',
            '::notice::Docs parity dispatch succeeded on attempt 3',
          ],
        ],
      },
    ];

    for (const scenario of scenarios) {
      const recorded = await runDispatchSteps(runs, scenario);
      expect(recorded.statuses, `${scenario.name} step exits: ${recorded.details.join(' | ')}`).toEqual([0, 0]);
      expect(recorded.invocations, `${scenario.name} gh invocations`).toEqual([
        ...repeat(pushDispatchArgs, scenario.pushCi.length),
        ...repeat(docsDispatchArgs, scenario.docs.length),
      ]);
      expect(recorded.summary, `${scenario.name} step summary`).toEqual(scenario.expectedSummary);
      expect(recorded.annotations, `${scenario.name} annotations`).toEqual(scenario.expectedAnnotations);
    }
  });

  test('both dispatched workflows keep manual dispatch', () => {
    for (const file of ['push-ci.yml', 'docs-parity.yml']) {
      const parsed = Bun.YAML.parse(
        fs.readFileSync(path.join(workflowDirectory, file), 'utf8')
      ) as Workflow;
      expect(Object.keys(parsed.on), `${file} must keep workflow_dispatch`).toContain('workflow_dispatch');
    }
  });

  test('the request job carries no extra permissions gate and the workflow never cancels', () => {
    const job = requestJobs[0][1] as Job & { permissions?: unknown; 'continue-on-error'?: unknown };
    expect(job.permissions).toBeUndefined();
    expect(job.if).toBeUndefined();
    expect(job['continue-on-error']).toBe(true);
    expect(requestWorkflow.concurrency!['cancel-in-progress']).toBe(false);
  });

  test('the release process bounds re-pushes and mails the tools lead after two fresh refs', () => {
    const releaseProcess = fs.readFileSync(path.join(repoRoot, 'docs/release-process.md'), 'utf8');
    expect(releaseProcess).toContain('at most 2\nfresh `ci/` refs per SHA');
    expect(releaseProcess).toContain('mails tools-lead');
    expect(releaseProcess).toContain('10 minutes after the push');
    expect(releaseProcess).toContain('same SHA to a fresh `ci/<name>` ref');
  });
});

describe('required check names', () => {
  const docsParitySource = fs.readFileSync(path.join(workflowDirectory, 'docs-parity.yml'), 'utf8');
  const docsParityWorkflow = Bun.YAML.parse(docsParitySource) as Workflow;
  const docsParityJob = docsParityWorkflow.jobs['docs-parity'];
  const gateTrustedExpression = String(step('ci-gate', 'Verify every applicable job succeeded').env!.TRUSTED);
  const trustedAssociations = ['COLLABORATOR', 'MEMBER', 'OWNER'];
  const untrustedAssociations = [
    'CONTRIBUTOR',
    'FIRST_TIME_CONTRIBUTOR',
    'FIRST_TIMER',
    'NONE',
    'MANNEQUIN',
  ];
  const eventCases: { eventName: string; authorAssociation: string }[] = [
    { eventName: 'push', authorAssociation: '' },
    { eventName: 'workflow_dispatch', authorAssociation: '' },
    ...[...trustedAssociations, ...untrustedAssociations].map((authorAssociation) => ({
      eventName: 'pull_request',
      authorAssociation,
    })),
  ];

  function trustedAssociationsOf(expression: string, label: string): string[] {
    const match =
      /contains\s*\(\s*fromJSON\s*\(\s*'([^']*)'\s*\)\s*,\s*github\.event\.pull_request\.author_association\s*\)/.exec(
        expression
      );
    if (!match) throw new Error(`${label} carries no trusted author association list: ${expression}`);
    const parsed = JSON.parse(match[1]) as unknown;
    if (!Array.isArray(parsed) || parsed.some((entry) => typeof entry !== 'string')) {
      throw new Error(`${label} trusted author association list must be an array of strings: ${expression}`);
    }
    return [...(parsed as string[])].sort();
  }

  function evalCondition(
    expression: string,
    eventName: string,
    authorAssociation: string
  ): boolean {
    const context = nameContext(eventName, authorAssociation);
    const trimmed = expression.trim();
    return trimmed.startsWith('${{')
      ? truthy(evalActionsTemplate(trimmed, context))
      : truthy(evalActionsExpr(trimmed, context));
  }

  function nameContext(eventName: string, authorAssociation: string): ExprContext {
    return {
      'github.event_name': eventName,
      'github.event.pull_request.author_association': authorAssociation,
      'needs.landed.outputs.proven': 'false',
    };
  }

  function jobName(job: Job, eventName: string, authorAssociation: string): string {
    expect(job.name, 'job must carry an expression name').toBeDefined();
    return String(evalActionsTemplate(job.name as string, nameContext(eventName, authorAssociation)));
  }

  test('the gate job is named exactly CI Gate in every trusted case', () => {
    for (const [eventName, author] of [
      ['push', ''],
      ['workflow_dispatch', ''],
      ['pull_request', 'OWNER'],
      ['pull_request', 'MEMBER'],
      ['pull_request', 'COLLABORATOR'],
    ] as [string, string][]) {
      expect(jobName(jobs['ci-gate'], eventName, author), `${eventName}/${author}`).toBe('CI Gate');
    }
  });

  test('an untrusted fork pull request never produces the CI Gate check name', () => {
    expect(jobName(jobs['ci-gate'], 'pull_request', 'NONE')).toBe('CI Gate (untrusted fork, not run)');
    expect(jobName(jobs['ci-gate'], 'pull_request', 'CONTRIBUTOR')).toBe('CI Gate (untrusted fork, not run)');
  });

  test('the docs parity job is named exactly Assert documentation parity and freshness in every trusted case', () => {
    for (const [eventName, author] of [
      ['push', ''],
      ['workflow_dispatch', ''],
      ['pull_request', 'OWNER'],
      ['pull_request', 'MEMBER'],
      ['pull_request', 'COLLABORATOR'],
    ] as [string, string][]) {
      expect(
        jobName(docsParityJob, eventName, author),
        `${eventName}/${author}`
      ).toBe('Assert documentation parity and freshness');
    }
  });

  test('an untrusted fork pull request never produces the docs parity check name', () => {
    expect(jobName(docsParityJob, 'pull_request', 'NONE')).toBe(
      'Assert documentation parity and freshness (untrusted fork, not run)'
    );
  });

  test('the docs parity job condition stays true on manual dispatch', () => {
    expect(docsParityJob.if).toBeDefined();
    expect(
      Boolean(evalActionsExpr(docsParityJob.if as string, nameContext('workflow_dispatch', '')))
    ).toBe(true);
  });

  test('the docs parity job condition stays false only for untrusted pull requests', () => {
    expect(
      Boolean(evalActionsExpr(docsParityJob.if as string, nameContext('pull_request', 'NONE')))
    ).toBe(false);
    expect(
      Boolean(evalActionsExpr(docsParityJob.if as string, nameContext('pull_request', 'OWNER')))
    ).toBe(true);
    expect(Boolean(evalActionsExpr(docsParityJob.if as string, nameContext('push', '')))).toBe(true);
  });

  test('the gate and docs names, docs condition, source conditions, and gate trust agree for every association and event', () => {
    const sourceConditions = everyEventJobs.map(
      ([name, job]) => [`push-ci:${name}`, String(job.if)] as const
    );
    expect(sourceConditions.length).toBeGreaterThan(0);
    expect(docsParityJob.if, 'docs parity must gate on its parsed if field').toBeDefined();

    for (const { eventName, authorAssociation } of eventCases) {
      const label = `${eventName}/${authorAssociation || 'no-pr'}`;
      const gateName = jobName(jobs['ci-gate'], eventName, authorAssociation);
      const docsName = jobName(docsParityJob, eventName, authorAssociation);
      const gateTrusted = evalCondition(gateTrustedExpression, eventName, authorAssociation);
      const docsRuns = evalCondition(String(docsParityJob.if), eventName, authorAssociation);
      const trustedCase = gateTrusted;

      expect(gateName === 'CI Gate', `${label} gate required name exactly when trusted`).toBe(trustedCase);
      expect(
        docsName === 'Assert documentation parity and freshness',
        `${label} docs required name exactly when trusted`
      ).toBe(trustedCase);
      expect(docsRuns, `${label} docs condition agrees with gate trust`).toBe(trustedCase);
      for (const [conditionLabel, condition] of sourceConditions) {
        expect(
          evalCondition(condition, eventName, authorAssociation),
          `${label} ${conditionLabel} agrees with gate trust`
        ).toBe(trustedCase);
      }
      if (eventName === 'pull_request' && trustedCase) {
        expect(trustedAssociations, `${label} must be a trusted association`).toContain(authorAssociation);
      }
      if (eventName === 'pull_request' && !trustedCase) {
        expect(untrustedAssociations, `${label} must be an untrusted association`).toContain(authorAssociation);
      }
    }
  });

  test('the trusted association list is identical in both names, the docs condition, every source condition, and the gate trust expression', () => {
    const expressions: [string, string][] = [
      ['push-ci:ci-gate name', String(jobs['ci-gate'].name)],
      ['docs-parity:docs-parity name', String(docsParityJob.name)],
      ['docs-parity:docs-parity if', String(docsParityJob.if)],
      ['push-ci:ci-gate TRUSTED', gateTrustedExpression],
      ...everyEventJobs.map(([name, job]) => [`push-ci:${name} if`, String(job.if)] as [string, string]),
    ];
    const expected = [...trustedAssociations].sort();
    for (const [label, expression] of expressions) {
      expect(trustedAssociationsOf(expression, label), `${label} trusted list`).toEqual(expected);
    }
  });

  test('a docs condition narrowed to OWNER alone fails the parsed-if contract', () => {
    const narrowed =
      "contains(fromJSON('[\"OWNER\"]'), github.event.pull_request.author_association) || github.event_name != 'pull_request'";
    expect(trustedAssociationsOf(narrowed, 'narrowed docs condition')).not.toEqual(
      [...trustedAssociations].sort()
    );
    for (const authorAssociation of ['MEMBER', 'COLLABORATOR']) {
      expect(
        evalCondition(narrowed, 'pull_request', authorAssociation),
        `${authorAssociation} would be skipped by an OWNER-only docs condition`
      ).toBe(false);
      expect(
        evalCondition(String(docsParityJob.if), 'pull_request', authorAssociation),
        `${authorAssociation} must still run the docs parity job`
      ).toBe(true);
    }
  });

  test('malformed fromJSON and the gate association array fail evaluation', () => {
    const context = nameContext('pull_request', 'OWNER');
    expect(() =>
      evalActionsExpr(
        "contains(fromJSON('[\"COLLABORATOR\" \"MEMBER\",\"OWNER\"]'), github.event.pull_request.author_association)",
        context
      )
    ).toThrow();
    expect(() => evalActionsExpr("fromJSON('not json')", context)).toThrow();
    expect(() =>
      trustedAssociationsOf(
        "contains(fromJSON('[\"COLLABORATOR\" \"MEMBER\",\"OWNER\"]'), github.event.pull_request.author_association)",
        'malformed gate array'
      )
    ).toThrow();
    const gateName = String(jobs['ci-gate'].name);
    const commaRemoved = gateName.replace('["COLLABORATOR","MEMBER"', '["COLLABORATOR" "MEMBER"');
    expect(commaRemoved).not.toBe(gateName);
    expect(() => evalActionsTemplate(commaRemoved, context)).toThrow();
  });

  test('contains distinguishes array membership from string search and compares case-insensitively', () => {
    const context = nameContext('pull_request', 'owner');
    expect(
      evalActionsExpr(
        "contains(fromJSON('[\"OWNER\"]'), github.event.pull_request.author_association)",
        context
      )
    ).toBe(true);
    expect(
      evalActionsExpr(
        "contains(fromJSON('[\"OWNER\"]'), github.event.pull_request.author_association)",
        nameContext('pull_request', 'OWN')
      )
    ).toBe(false);
    expect(evalActionsExpr("contains('xxownerxx', 'OWNER')", {})).toBe(true);
    expect(evalActionsExpr("contains('xxownerxx', 'own')", {})).toBe(true);
  });
});

describe('land gate statuses', () => {
  const recordStepName = 'Record the land gate on this commit';
  const dispatchOnly = "${{ github.event_name == 'workflow_dispatch' }}";
  const landGates: {
    file: string;
    jobKey: string;
    context: string;
    description: string;
    stepNames: string[];
    dispatchGate: 'job' | 'step';
    needs?: string[];
  }[] = [
    {
      file: 'push-ci.yml',
      jobKey: 'ci-gate',
      context: 'Land gate: Push CI',
      description: 'Every Push CI job succeeded on this commit',
      stepNames: ['Verify every applicable job succeeded', recordStepName],
      dispatchGate: 'step',
    },
    {
      file: 'docs-parity.yml',
      jobKey: 'docs-parity-land-gate',
      context: 'Land gate: docs parity',
      description: 'Documentation parity and freshness passed on this commit',
      stepNames: [recordStepName],
      dispatchGate: 'job',
      needs: ['docs-parity'],
    },
  ];
  const parsedWorkflow = (file: string) =>
    Bun.YAML.parse(fs.readFileSync(path.join(workflowDirectory, file), 'utf8')) as Workflow;
  const dispatchConditionOf = (gate: (typeof landGates)[number]) => {
    const job = parsedWorkflow(gate.file).jobs[gate.jobKey];
    return gate.dispatchGate === 'job' ? job.if : job.steps[job.steps.length - 1].if;
  };

  test('each gate job records its status last, only on dispatch, with the workflow token', () => {
    for (const gate of landGates) {
      const parsed = parsedWorkflow(gate.file);
      expect(parsed.permissions, `${gate.file} workflow permissions`).toEqual({ contents: 'read' });
      const job = parsed.jobs[gate.jobKey];
      expect(job, `${gate.file}:${gate.jobKey} must exist`).toBeDefined();
      expect(job.permissions, `${gate.file}:${gate.jobKey} permissions`).toEqual({ statuses: 'write' });
      expect(job['runs-on'], `${gate.file}:${gate.jobKey} runner`).toBe('ubuntu-latest');
      const steps = job.steps;
      expect(steps.map((candidate) => candidate.name)).toEqual(gate.stepNames);
      const record = steps[steps.length - 1];
      expect(record.env).toEqual({ GH_TOKEN: '${{ github.token }}' });
      expect(record.run).not.toContain('${{');
      expect(steps.filter((candidate) => (candidate.run ?? '').includes('statuses/'))).toEqual([record]);
      const condition = dispatchConditionOf(gate);
      expect(condition).toBe(dispatchOnly);
      expect(condition).not.toMatch(/\b(?:success|failure|always|cancelled)\(\)/);
      if (gate.dispatchGate === 'job') expect(record.if).toBeUndefined();
      for (const event of ['push', 'pull_request', 'pull_request_target', 'schedule', 'workflow_run', 'workflow_dispatch']) {
        const runs = truthy(evalActionsTemplate(condition!, { 'github.event_name': event }));
        expect(runs, `${gate.file} record on ${event}`).toBe(event === 'workflow_dispatch');
      }
    }
  });

  test('no status writer checks out, runs an action, or runs repository code', () => {
    for (const gate of landGates) {
      const job = parsedWorkflow(gate.file).jobs[gate.jobKey];
      for (const [index, candidate] of job.steps.entries()) {
        expect(candidate.uses, `${gate.file}:${gate.jobKey}:steps[${index}] uses`).toBeUndefined();
        expect(candidate.with, `${gate.file}:${gate.jobKey}:steps[${index}] with`).toBeUndefined();
        expect(candidate.run ?? '', `${gate.file}:${gate.jobKey}:steps[${index}] run`).not.toMatch(
          /\b(?:cargo|bun|bunx|npm|npx|node|pnpm|yarn|python\d*|make|git)\b|\.\/|actions\/(?:checkout|download-artifact|cache)/
        );
      }
      expect(job.needs, `${gate.file}:${gate.jobKey} needs`).toEqual(
        gate.needs ?? sourceJobs.map(([name]) => name)
      );
    }
    const docs = parsedWorkflow('docs-parity.yml');
    expect(Object.keys(docs.jobs)).toEqual(['landed', 'docs-parity', 'docs-parity-land-gate']);
    expect(docs.jobs['docs-parity'].permissions).toBeUndefined();
    expect(JSON.stringify(docs.jobs['docs-parity'])).not.toContain('statuses');
    expect(JSON.stringify(docs.jobs['docs-parity'])).not.toContain('github.token');
  });

  test('no other workflow, job or step can write commit statuses', () => {
    const files = fs.readdirSync(workflowDirectory).filter((file) => /\.ya?ml$/.test(file)).sort();
    const writers: string[] = [];
    const posters: string[] = [];
    for (const file of files) {
      const parsed = parsedWorkflow(file);
      const writes = (permissions: Job['permissions']) =>
        permissions === 'write-all' ||
        (typeof permissions === 'object' && 'statuses' in permissions && permissions.statuses !== 'read');
      if (writes(parsed.permissions)) writers.push(file);
      for (const [name, job] of Object.entries(parsed.jobs)) {
        if (writes(job.permissions)) {
          writers.push(`${file}:${name}`);
        }
        (job.steps ?? []).forEach((candidate, index) => {
          if (/statuses\/|\/statuses\b/.test(candidate.run ?? '')) posters.push(`${file}:${name}:steps[${index}]`);
        });
      }
      expect(fs.readFileSync(path.join(workflowDirectory, file), 'utf8')).not.toContain('write-all');
    }
    expect(writers).toEqual(['docs-parity.yml:docs-parity-land-gate', 'push-ci.yml:ci-gate']);
    expect(posters).toEqual([
      'docs-parity.yml:docs-parity-land-gate:steps[0]',
      `push-ci.yml:ci-gate:steps[${parsedWorkflow('push-ci.yml').jobs['ci-gate'].steps.length - 1}]`,
    ]);
  });

  test('the record step posts exactly one success status for the checked commit', async () => {
    for (const gate of landGates) {
      const job = parsedWorkflow(gate.file).jobs[gate.jobKey];
      const run = job.steps[job.steps.length - 1].run!;
      const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-land-gate-stub-'));
      try {
        const binDirectory = path.join(directory, 'bin');
        fs.mkdirSync(binDirectory);
        const callLog = path.join(directory, 'calls.txt');
        fs.writeFileSync(
          path.join(binDirectory, 'gh'),
          [
            '#!/bin/sh',
            `{ printf 'gh\\037'; for argument in "$@"; do printf '%s\\037' "$argument"; done; printf '\\n'; } >> ${JSON.stringify(callLog)}`,
            'exit 0',
            '',
          ].join('\n'),
          { mode: 0o755 }
        );
        const result = await runChecked('bash', ['-e', '-c', run], {
          cwd: directory,
          env: {
            PATH: `${binDirectory}:${process.env.PATH ?? ''}`,
            GH_TOKEN: 'test-token',
            GITHUB_REPOSITORY: 'sittingmongoose/ai-account-center',
            GITHUB_SHA: 'b2684dd9ccc0f2e2a2098ba1a70dcd780f234225',
            GITHUB_SERVER_URL: 'https://github.com',
            GITHUB_RUN_ID: '4242',
          },
          allowFailure: true,
          timeoutMs: 20_000,
          label: `${gate.file} land gate record step`,
        });
        expect(result.status, result.detail).toBe(0);
        const invocations = fs
          .readFileSync(callLog, 'utf8')
          .split('\n')
          .filter((line) => line.length > 0)
          .map((line) => line.split('\x1f').slice(1, -1));
        expect(invocations).toEqual([
          [
            'api',
            'repos/sittingmongoose/ai-account-center/statuses/b2684dd9ccc0f2e2a2098ba1a70dcd780f234225',
            '-f',
            'state=success',
            '-f',
            `context=${gate.context}`,
            '-f',
            `description=${gate.description}`,
            '-f',
            'target_url=https://github.com/sittingmongoose/ai-account-center/actions/runs/4242',
          ],
        ]);
      } finally {
        fs.rmSync(directory, { recursive: true, force: true });
      }
    }
  });

  test('a failing gate never reaches the record step', () => {
    const job = parsedWorkflow('push-ci.yml').jobs['ci-gate'];
    const verifyIndex = job.steps.findIndex((candidate) => candidate.name === 'Verify every applicable job succeeded');
    expect(verifyIndex).toBe(0);
    expect(job.steps[verifyIndex]['continue-on-error']).toBeUndefined();
    const record = job.steps[job.steps.length - 1];
    for (const priorFailed of [false, true]) {
      const context: ExprContext = {
        'github.event_name': 'workflow_dispatch',
        'success()': !priorFailed,
        'failure()': priorFailed,
        'always()': true,
        'cancelled()': false,
      };
      const reached = Boolean(context['success()']) && truthy(evalActionsTemplate(record.if!, context));
      expect(reached, `record step after a ${priorFailed ? 'failed' : 'passing'} gate`).toBe(!priorFailed);
    }
  });

  test('the docs publisher runs only after the docs job succeeds', () => {
    const docs = parsedWorkflow('docs-parity.yml');
    const publisher = docs.jobs['docs-parity-land-gate'];
    expect(publisher['continue-on-error']).toBeUndefined();
    expect(docs.jobs['docs-parity']['continue-on-error']).toBeUndefined();
    for (const [index, candidate] of docs.jobs['docs-parity'].steps.entries()) {
      expect(candidate['continue-on-error'], `docs-parity:steps[${index}]`).toBeUndefined();
    }
    for (const result of ['success', 'failure', 'cancelled', 'skipped']) {
      const context: ExprContext = {
        'github.event_name': 'workflow_dispatch',
        'needs.docs-parity.result': result,
        'success()': result === 'success',
        'failure()': result === 'failure',
        'always()': true,
        'cancelled()': result === 'cancelled',
      };
      const reached = Boolean(context['success()']) && truthy(evalActionsTemplate(publisher.if!, context));
      expect(reached, `docs publisher after a ${result} docs job`).toBe(result === 'success');
    }
  });

  test('the landing docs name both land gate contexts', () => {
    const docs = fs.readFileSync(path.join(repoRoot, 'docs/release-process.md'), 'utf8');
    for (const gate of landGates) expect(docs).toContain(`\`${gate.context}\``);
  });
});
