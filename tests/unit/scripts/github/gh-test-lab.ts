import { afterEach, setDefaultTimeout } from 'bun:test';
import { spawnSync } from 'node:child_process';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import { TEST_TIMEOUT_MS, installProcessGroupCleanup, runChecked } from './bounded-subprocess';
import type { StandInPlan, StandInRun } from './github-stand-in';

const repoRoot = path.resolve(import.meta.dir, '../../../..');
export const tool = path.join(repoRoot, 'scripts/github/gh-test');
const standIn = path.join(import.meta.dir, 'github-stand-in.ts');
export const workflowDirectory = path.join(repoRoot, '.github/workflows');
export const pushCiSource = fs.readFileSync(path.join(workflowDirectory, 'push-ci.yml'), 'utf8');

export type Lab = { root: string; checkout: string; remote: string; state: string; logs: string; head: string };
export type Outcome = { status: number | null; stdout: string; stderr: string; results: string[]; run?: StandInRun };

const labs: string[] = [];

export function installLabs(): void {
  setDefaultTimeout(TEST_TIMEOUT_MS);
  installProcessGroupCleanup();
  afterEach(() => {
    for (const root of labs.splice(0)) fs.rmSync(root, { recursive: true, force: true });
  });
}

export function git(cwd: string, ...args: string[]): string {
  const done = spawnSync('git', args, { cwd, encoding: 'utf8' });
  if (done.status !== 0) throw new Error(`git ${args.join(' ')}: ${done.stderr}`);
  return done.stdout.trim();
}

export function addWorkflow(lab: Lab, name: string, source: string): Lab {
  fs.writeFileSync(path.join(lab.checkout, '.github/workflows', name), source);
  git(lab.checkout, 'add', '.');
  git(lab.checkout, 'commit', '--quiet', '-m', `the ${name} workflow`);
  lab.head = git(lab.checkout, 'rev-parse', 'HEAD');
  return lab;
}

export function makeLab(pushCi = pushCiSource): Lab {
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
  fs.writeFileSync(
    path.join(root, 'bin/ssh'),
    `#!/bin/sh
for asked; do :; done
case "$asked" in
  "git-receive-pack 'sittingmongoose/ai-account-center.git'" | "git-receive-pack '/sittingmongoose/ai-account-center.git'")
    case " $* " in
      *" git@github.com $asked "* | *" github.com $asked "* | *" -p 22 git@github.com $asked "* | *" -p 443 git@ssh.github.com $asked "*)
        exec git receive-pack '${lab.remote}' ;;
    esac ;;
esac
echo "no such repository: $asked" >&2
exit 1
`,
    { mode: 0o755 }
  );
  fs.writeFileSync(path.join(lab.checkout, '.github/workflows/push-ci.yml'), pushCi);
  git(root, 'init', '--quiet', '--bare', lab.remote);
  git(lab.checkout, 'init', '--quiet');
  git(lab.checkout, 'remote', 'add', 'origin', 'git@github.com:sittingmongoose/ai-account-center.git');
  git(lab.checkout, 'config', 'user.name', 'lab');
  git(lab.checkout, 'config', 'user.email', 'lab@example.test');
  git(lab.checkout, 'add', '.');
  git(lab.checkout, 'commit', '--quiet', '-m', 'the head under test');
  lab.head = git(lab.checkout, 'rev-parse', 'HEAD');
  return lab;
}

export async function runTool(
  lab: Lab,
  what: { script: string; on?: string; keep?: string } | 'push-ci' | 'clock-ahead',
  plan: StandInPlan = {},
  env: Record<string, string> = {}
): Promise<Outcome> {
  const args = ['fu-lab', '--logs', lab.logs];
  if (what === 'push-ci' || what === 'clock-ahead') {
    args.push(`--${what}`);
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
      GIT_ALLOW_PROTOCOL: 'file:ssh',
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

export const branchesOf = (lab: Lab) => git(lab.remote, 'for-each-ref', '--format=%(refname)');
