import { afterEach, describe, expect, setDefaultTimeout, test } from 'bun:test';
import { spawnSync } from 'node:child_process';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import { TEST_TIMEOUT_MS, installProcessGroupCleanup, runChecked } from './bounded-subprocess';
import { type StandInPlan, type StandInRun, type StandInWorkflow, computersOf } from './github-stand-in';

const repoRoot = path.resolve(import.meta.dir, '../../../..');
const tool = path.join(repoRoot, 'scripts/github/gh-test');
const standIn = path.join(import.meta.dir, 'github-stand-in.ts');
const workflowDirectory = path.join(repoRoot, '.github/workflows');
const pushCiSource = fs.readFileSync(path.join(workflowDirectory, 'push-ci.yml'), 'utf8');

type AnyJob = Record<string, unknown> & { steps: { uses?: string; with?: Record<string, unknown> }[] };
type AnyWorkflow = {
  on: Record<string, null | { branches?: string[]; paths?: string[] }>;
  jobs: Record<string, AnyJob>;
};
type Lab = { root: string; checkout: string; remote: string; state: string; logs: string; head: string };
type Outcome = { status: number | null; stdout: string; stderr: string; results: string[]; run?: StandInRun };

const labs: string[] = [];
setDefaultTimeout(TEST_TIMEOUT_MS);
installProcessGroupCleanup();
afterEach(() => {
  for (const root of labs.splice(0)) fs.rmSync(root, { recursive: true, force: true });
});

function git(cwd: string, ...args: string[]): string {
  const done = spawnSync('git', args, { cwd, encoding: 'utf8' });
  if (done.status !== 0) throw new Error(`git ${args.join(' ')}: ${done.stderr}`);
  return done.stdout.trim();
}

function addWorkflow(lab: Lab, name: string, source: string): Lab {
  fs.writeFileSync(path.join(lab.checkout, '.github/workflows', name), source);
  git(lab.checkout, 'add', '.');
  git(lab.checkout, 'commit', '--quiet', '-m', `the ${name} workflow`);
  lab.head = git(lab.checkout, 'rev-parse', 'HEAD');
  return lab;
}

function makeLab(pushCi = pushCiSource): Lab {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-gh-test-'));
  labs.push(root);
  const lab = {
    root,
    checkout: path.join(root, 'checkout'),
    remote: path.join(root, 'remote.git'),
    state: path.join(root, 'state'),
    logs: path.join(root, 'logs'),
    head: '',
  };
  fs.mkdirSync(path.join(lab.checkout, '.github/workflows'), { recursive: true });
  fs.mkdirSync(path.join(root, 'bin'));
  fs.mkdirSync(lab.state);
  fs.writeFileSync(path.join(root, 'bin/gh'), `#!/bin/sh\nexec '${process.execPath}' '${standIn}' "$@"\n`, {
    mode: 0o755,
  });
  fs.writeFileSync(path.join(lab.checkout, '.github/workflows/push-ci.yml'), pushCi);
  git(root, 'init', '--quiet', '--bare', lab.remote);
  git(lab.checkout, 'init', '--quiet');
  git(lab.checkout, 'config', 'user.name', 'lab');
  git(lab.checkout, 'config', 'user.email', 'lab@example.test');
  git(lab.checkout, 'add', '.');
  git(lab.checkout, 'commit', '--quiet', '-m', 'the head under test');
  lab.head = git(lab.checkout, 'rev-parse', 'HEAD');
  return lab;
}

async function runTool(
  lab: Lab,
  what: { script: string; on?: string; keep?: string } | 'push-ci',
  plan: StandInPlan = {},
  env: Record<string, string> = {}
): Promise<Outcome> {
  const args = ['fu-lab', '--logs', lab.logs];
  if (what === 'push-ci') {
    args.push('--push-ci');
  } else {
    const file = path.join(lab.root, 'lane.sh');
    fs.writeFileSync(file, what.script);
    args.push('--on', what.on ?? 'linux', file);
    if (what.keep) args.push('--keep', what.keep);
  }
  const done = await runChecked(tool, args, {
    cwd: lab.checkout,
    allowFailure: true,
    timeoutMs: 20_000,
    env: {
      PATH: `${path.join(lab.root, 'bin')}:${process.env.PATH}`,
      HOME: lab.root,
      GH_TEST_POLL_SECONDS: '0',
      STAND_IN_STATE: lab.state,
      STAND_IN_REMOTE: lab.remote,
      STAND_IN_PLAN: JSON.stringify(plan),
      GIT_CONFIG_COUNT: '1',
      GIT_CONFIG_KEY_0: `url.${lab.remote}.insteadOf`,
      GIT_CONFIG_VALUE_0: 'git@github.com:sittingmongoose/ai-account-center.git',
      ...env,
    },
  });
  const record = path.join(lab.state, 'run.json');
  return {
    status: done.status,
    stdout: done.stdout,
    stderr: done.stderr,
    results: done.stdout
      .split('\n')
      .filter((line) => line.startsWith('RESULT '))
      .map((line) => line.replace(/, log .*/, '')),
    run: fs.existsSync(record) ? (JSON.parse(fs.readFileSync(record, 'utf8')) as StandInRun) : undefined,
  };
}

const branchesOf = (lab: Lab) => git(lab.remote, 'for-each-ref', '--format=%(refname)');


const lane = { script: 'echo fine' };
const workflow = (on: string) => `name: Another\non:\n${on}jobs:\n  work:\n    runs-on: ubuntu-latest\n    steps:\n      - run: 'true'\n`;
const say = (what: string, done: Outcome) =>
  console.log(`REV2 ${what}: exit ${done.status}, pushed ${done.run !== undefined}, says ${done.stderr.trim().slice(0, 230)}`);

describe('rev2: a script lane and push-ci.yml itself', () => {
  test('refuses a push-ci.yml that does not load', async () => {
    const done = await runTool(makeLab('on:\n  push:\njobs: [\n'), lane);
    say('push-ci.yml broken', done);
    expect(done.status).toBe(2);
    expect(done.run).toBeUndefined();
  });
  test('refuses a push-ci.yml with a duplicate key', async () => {
    const done = await runTool(makeLab(pushCiSource.replace('permissions:\n', 'permissions: {}\npermissions:\n')), lane);
    say('push-ci.yml duplicate key', done);
    expect(done.status).toBe(2);
  });
  test('refuses a push-ci.yml that starts on every push', async () => {
    const done = await runTool(makeLab(workflow('  push:\n')), lane);
    say('push-ci.yml on every push', done);
    expect(done.status).toBe(2);
  });
  test('neighbour: the sound push-ci.yml goes through', async () => {
    const done = await runTool(makeLab(), lane);
    say('push-ci.yml sound', done);
    expect(done.status).toBe(0);
  });
  test('neighbour: any other broken file is refused', async () => {
    const done = await runTool(addWorkflow(makeLab(), 'other.yml', 'on:\n  push:\njobs: [\n'), lane);
    say('other.yml broken', done);
    expect(done.status).toBe(2);
  });
});

describe('rev2: which pushes start a workflow', () => {
  const cases: [string, string, number][] = [
    ['only tags', "  push:\n    tags: ['v*']\n", 0],
    ['a yes and a no that spares the lanes', "  push:\n    branches: ['**', '!lane/**']\n", 0],
    ['branches-ignore names the lanes', "  push:\n    branches-ignore: ['lane/**']\n", 0],
    ['a star that stops at a slash', "  push:\n    branches: ['*']\n", 0],
    ['a branch that is made', '  create:\n', 2],
    ['branches-ignore names main', '  push:\n    branches-ignore: [main]\n', 2],
    ['every push', '  push:\n', 2],
    ['only main', '  push:\n    branches: [main]\n', 0],
    ['tags beside branches-ignore', "  push:\n    tags: ['v*']\n    branches-ignore: [main]\n", 2],
    ['tags beside branches-ignore of the lanes', "  push:\n    tags: ['v*']\n    branches-ignore: ['lane/**']\n", 0],
    ['a no and then a yes again', "  push:\n    branches: ['**', '!lane/**', 'lane/f*']\n", 2],
    ['a no and then a yes for others', "  push:\n    branches: ['**', '!lane/**', 'release/**']\n", 0],
    ['letters in brackets', "  push:\n    branches: ['lane/[a-z]**']\n", 2],
    ['a letter and a plus', "  push:\n    branches: ['[a-z]+/**']\n", 2],
    ['a letter and a question mark', "  push:\n    branches: ['lanes?/**']\n", 2],
    ['a no in brackets', "  push:\n    branches: ['**', '!lane/[0-9]**']\n", 2],
    ['branches-ignore in brackets', "  push:\n    branches-ignore: ['lane/[0-9]**']\n", 2],
    ['only a tag that is ignored', "  push:\n    tags-ignore: ['v*']\n", 0],
  ];
  for (const [what, on, want] of cases) {
    test(what, async () => {
      const done = await runTool(addWorkflow(makeLab(), 'other.yml', workflow(on)), lane);
      say(what, done);
      expect(done.status).toBe(want);
    });
  }
});
