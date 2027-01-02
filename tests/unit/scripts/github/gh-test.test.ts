import { describe, expect, test } from 'bun:test';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { runChecked } from './bounded-subprocess';
import {
  type Lab,
  type Outcome,
  addWorkflow,
  branchesOf,
  git,
  installLabs,
  makeLab,
  pushCiSource,
  runTool,
  tool,
  workflowDirectory,
} from './gh-test-lab';
import { type StandInWorkflow, computersOf } from './github-stand-in';

installLabs();

type AnyJob = Record<string, unknown> & { steps: { uses?: string; with?: Record<string, unknown> }[] };
type AnyWorkflow = {
  on: Record<string, null | { branches?: string[]; paths?: string[] }>;
  jobs: Record<string, AnyJob>;
};

const pushesTo = (lab: Lab, address: string) => git(lab.checkout, 'remote', 'set-url', 'origin', address);
function makeForeign(lab: Lab): { foreign: string; arrived: () => boolean } {
  const foreign = path.join(lab.root, 'foreign.git');
  const sign = path.join(lab.root, 'arrived');
  git(lab.root, 'init', '--quiet', '--bare', foreign);
  fs.writeFileSync(path.join(foreign, 'hooks/post-receive'), `#!/bin/sh\ntouch '${sign}'\n`, { mode: 0o755 });
  return { foreign, arrived: () => fs.existsSync(sign) };
}

describe('the computer the tool runs on', () => {
  test('a computer whose own text encoding is not UTF-8 reads and keeps the log as it is', async () => {
    const lab = makeLab();
    const narrow = { LC_ALL: 'C', PYTHONUTF8: '0', PYTHONCOERCECLOCALE: '0' };
    const done = await runTool(lab, { script: 'echo "error: \u2713 \u00fcber"\nexit 3' }, {}, narrow);
    expect(done.results, done.stderr).toEqual(['RESULT ubuntu-latest: FAILED (exit 3)']);
    expect(done.stdout).toContain('error: \u2713 \u00fcber');
    const [log] = fs.readdirSync(lab.logs);
    expect(fs.readFileSync(path.join(lab.logs, log), 'utf8')).toContain('error: \u2713 \u00fcber');
  });

  test('a checkout that pushes by https reaches AAC by https, or by ssh where git is told so', async () => {
    const lab = makeLab();
    pushesTo(lab, 'https://github.com/sittingmongoose/ai-account-center.git');
    const plain = await runTool(lab, { script: 'true' });
    expect(plain.stderr).toContain("transport 'https' not allowed");
    expect(plain.run).toBeUndefined();
    git(lab.checkout, 'config', 'url.git@github.com:.pushInsteadOf', 'https://github.com/');
    const done = await runTool(lab, { script: 'true' });
    expect(done.results, done.stderr).toEqual(['RESULT ubuntu-latest: PASSED']);
    expect(branchesOf(lab)).toBe('');
  });

  const aac = 'git@github.com:sittingmongoose/ai-account-center.git';
  const config = (lab: Lab, ...words: string[]) => git(lab.checkout, 'config', ...words);
  const elsewhere: [string, (lab: Lab, foreign: string) => void][] = [
    ['another address', (lab, foreign) => pushesTo(lab, foreign)],
    ['another push address', (lab, foreign) => config(lab, 'remote.origin.pushurl', foreign)],
    [
      'a second address before its own',
      (lab, foreign) => {
        config(lab, 'remote.origin.url', foreign);
        config(lab, '--add', 'remote.origin.url', aac);
      },
    ],
    ['a second address after its own', (lab, foreign) => config(lab, '--add', 'remote.origin.url', foreign)],
    [
      "an address of its own that git's settings send elsewhere",
      (lab, foreign) => config(lab, `url.${foreign}.pushInsteadOf`, aac),
    ],
    [
      'an address of its own only after a second rewriting',
      (lab, foreign) => {
        pushesTo(lab, 'https://github.com/sittingmongoose/ai-account-center.git');
        config(lab, 'url.git@github.com:.insteadOf', 'https://github.com/');
        config(lab, `url.${foreign}.insteadOf`, aac);
      },
    ],
    [
      'a folder with the name of the address',
      (lab, foreign) => {
        const folder = path.join(lab.root, 'github.com/sittingmongoose/ai-account-center.git');
        fs.mkdirSync(path.dirname(folder), { recursive: true });
        fs.symlinkSync(foreign, folder);
        pushesTo(lab, folder);
      },
    ],
  ];
  for (const [what, change] of elsewhere) {
    test(`a checkout that pushes to ${what} is refused and nothing arrives there`, async () => {
      const lab = makeLab();
      const { foreign, arrived } = makeForeign(lab);
      change(lab, foreign);
      const done = await runTool(lab, { script: 'true' });
      expect(arrived()).toBe(false);
      expect(done.stderr).toContain('this checkout pushes to another place than sittingmongoose/ai-account-center');
      expect(done.status).toBe(2);
      expect(done.run).toBeUndefined();
      expect(branchesOf(lab)).toBe('');
    });
  }

  for (const name of ['origin', 'others']) {
    test(`a group of remotes named ${name} gets nothing: the lane reaches AAC only`, async () => {
      const lab = makeLab();
      const { foreign, arrived } = makeForeign(lab);
      config(lab, 'remote.stray.url', foreign);
      config(lab, `remotes.${name}`, 'stray');
      const done = await runTool(lab, { script: 'true' });
      expect(arrived()).toBe(false);
      expect(done.results, done.stderr).toEqual(['RESULT ubuntu-latest: PASSED']);
      expect(branchesOf(lab)).toBe('');
    });
  }

  test('a helper program set for origin gets nothing: the lane reaches AAC only', async () => {
    const lab = makeLab();
    const { foreign, arrived } = makeForeign(lab);
    config(lab, 'remote.origin.vcs', 'stray');
    fs.writeFileSync(
      path.join(lab.root, 'bin/git-remote-stray'),
      `#!/bin/sh\nexec git remote-ext origin 'git %s ${foreign}'\n`,
      { mode: 0o755 }
    );
    const done = await runTool(lab, { script: 'true' }, {}, { GIT_ALLOW_PROTOCOL: 'file:ssh:stray:ext' });
    expect(arrived()).toBe(false);
    expect(done.results, done.stderr).toEqual(['RESULT ubuntu-latest: PASSED']);
  });

  test("git's settings from the environment are still asked, and none of them is lost", async () => {
    const lab = makeLab();
    const { foreign, arrived } = makeForeign(lab);
    const setting = (key: string, value: string) => ({
      GIT_CONFIG_COUNT: '1',
      GIT_CONFIG_KEY_0: key,
      GIT_CONFIG_VALUE_0: value,
    });
    const refused = await runTool(lab, { script: 'true' }, {}, setting('remote.origin.pushurl', foreign));
    expect(refused.stderr).toContain('this checkout pushes to another place than sittingmongoose/ai-account-center');
    expect(arrived()).toBe(false);
    const https = 'https://github.com/';
    pushesTo(lab, `${https}sittingmongoose/ai-account-center.git`);
    const done = await runTool(lab, { script: 'true' }, {}, setting('url.git@github.com:.insteadOf', https));
    expect(done.results, done.stderr).toEqual(['RESULT ubuntu-latest: PASSED']);

  });

  test('an ssh command git is given from the environment is still the way the lane goes', async () => {
    const lab = makeLab();
    const ownSsh = path.join(lab.root, 'bin', 'own-ssh');
    fs.copyFileSync(path.join(lab.root, 'bin', 'ssh'), ownSsh);
    fs.chmodSync(ownSsh, 0o755);
    fs.writeFileSync(path.join(lab.root, 'bin', 'ssh'), '#!/bin/sh\necho this way is closed >&2\nexit 1\n');
    pushesTo(lab, 'git@github.com:sittingmongoose/ai-account-center.git');
    const done = await runTool(lab, { script: 'true' }, {}, {
      GIT_CONFIG_COUNT: '1',
      GIT_CONFIG_KEY_0: 'core.sshCommand',
      GIT_CONFIG_VALUE_0: ownSsh,
    });
    expect(done.results, done.stderr).toEqual(['RESULT ubuntu-latest: PASSED']);
    expect(branchesOf(lab)).toBe('');
  });

  for (const address of [
    'github.com:sittingmongoose/ai-account-center.git',
    'git@github.com:/sittingmongoose/ai-account-center.git',
    'ssh://git@github.com/sittingmongoose/ai-account-center.git',
    'ssh://git@github.com:22/sittingmongoose/ai-account-center.git',
    'ssh://git@ssh.github.com:443/sittingmongoose/ai-account-center.git',
  ]) {
    test(`a checkout of ${address} reaches AAC`, async () => {
      const lab = makeLab();
      pushesTo(lab, address);
      const done = await runTool(lab, { script: 'true' });
      expect(done.results, done.stderr).toEqual(['RESULT ubuntu-latest: PASSED']);
      expect(branchesOf(lab)).toBe('');
    });
  }

  for (const address of [
    'https://github.com/sittingmongoose/ai-account-center',
    'https://github.com/Sittingmongoose/AI-Account-Center.git/',
    'https://someone@github.com/sittingmongoose/ai-account-center.git',
    'https://someone:planted-word@github.com/sittingmongoose/ai-account-center.git',
  ]) {
    test(`a checkout of ${address.replace(/:planted-word/, '')} goes to AAC by https, and no password is shown`, async () => {
      const lab = makeLab();
      pushesTo(lab, address);
      const done = await runTool(lab, { script: 'true' });
      expect(done.stderr).toContain("transport 'https' not allowed");
      expect(done.stderr).not.toContain('planted-word');
      expect(done.status).toBe(2);
    });
  }

  for (const address of [
    'https://example.test?@github.com/sittingmongoose/ai-account-center.git',
    'https://example.test#@github.com/sittingmongoose/ai-account-center.git',
    'example.test:x@github.com:sittingmongoose/ai-account-center.git',
    'https://notgithub.com/sittingmongoose/ai-account-center.git',
    'https://github.com@example.test/sittingmongoose/ai-account-center.git',
    'https://github.com/sittingmongoose/ai-account-center-copy.git',
    'git@github.com.example.test:sittingmongoose/ai-account-center.git',
    'https://someone:planted-word@example.test/sittingmongoose/ai-account-center.git',
    'https://someone:x@planted@example.test/sittingmongoose/ai-account-center.git',
  ]) {
    test(`a checkout of ${address.replace(/someone.*@/, '')} is refused, and no password is shown`, async () => {
      const lab = makeLab();
      pushesTo(lab, address);
      const done = await runTool(lab, { script: 'true' });
      expect(done.stderr).toContain('this checkout pushes to another place than sittingmongoose/ai-account-center');
      expect(done.stderr).not.toContain('planted-word');
      expect(done.stderr).not.toContain('planted');
      expect(done.stderr).not.toContain('someone');
      expect(done.status).toBe(2);
      expect(done.run).toBeUndefined();
    });
  }

  test('a checkout whose settings rewrite its address twice keeps the way git itself takes', async () => {
    const lab = makeLab();
    const https = 'https://github.com/';
    pushesTo(lab, `${https}sittingmongoose/ai-account-center.git`);
    git(lab.checkout, 'config', 'url.https://github.com/.insteadOf', 'git@github.com:');
    git(lab.checkout, 'config', 'url.git@github.com:.pushInsteadOf', https);
    const done = await runTool(lab, { script: 'true' });
    expect(done.results, done.stderr).toEqual(['RESULT ubuntu-latest: PASSED']);
    expect(branchesOf(lab)).toBe('');
  });

  test('a checkout without an origin is refused', async () => {
    const lab = makeLab();
    git(lab.checkout, 'remote', 'remove', 'origin');
    const done = await runTool(lab, { script: 'true' });
    expect(done.stderr).toContain('it has no origin');
    expect(done.status).toBe(2);
  });
});

describe('a script on GitHub', () => {
  test('passes on every computer: green run, exit 0, and the lane branch is gone afterwards', async () => {
    const lab = makeLab();
    const done = await runTool(lab, { script: 'git rev-parse HEAD^\nprintf "no newline at the end"', on: 'linux,mac' });
    expect(done.results, done.stderr).toEqual(['RESULT ubuntu-latest: PASSED', 'RESULT macos-latest: PASSED']);
    expect(done.status).toBe(0);
    expect(done.run!.colour).toBe('success');
    expect(done.run!.jobs[0].log).toContain(lab.head);
    expect(done.run!.workflow.on).toEqual({ push: { branches: [done.run!.branch] } });
    expect(done.run!.workflow.permissions).toEqual({ contents: 'read' });
    expect(branchesOf(lab)).toBe('');
    expect(git(lab.checkout, 'rev-parse', 'HEAD')).toBe(lab.head);
    expect(git(lab.checkout, 'status', '--porcelain')).toBe('');
  });

  test('fails: the run is still green, and the tool names the exit code and ends 1', async () => {
    const done = await runTool(makeLab(), { script: 'echo "error: planted"\nexit 7' });
    expect(done.results, done.stderr).toEqual(['RESULT ubuntu-latest: FAILED (exit 7)']);
    expect(done.stdout).toContain('error: planted');
    expect(done.status).toBe(1);
    expect(done.run!.colour).toBe('success');
  });

  test('hangs with a helper of its own: both are ended, the run is green and the tool ends 1', async () => {
    const done = await runTool(
      makeLab(),
      { script: 'sleep 600 &\nsleep 600' },
      {},
      { GH_TEST_MINUTES: '0.03' }
    );
    expect(done.results, done.stderr).toEqual(['RESULT ubuntu-latest: FAILED (exit timeout)']);
    expect(done.status).toBe(1);
    expect(done.run!.colour).toBe('success');
  });

  test('prints a result line of its own: only the runner speaks for the script', async () => {
    const done = await runTool(makeLab(), { script: 'echo "lane-result-00000000: 0"\nexit 3' });
    expect(done.results, done.stderr).toEqual(['RESULT ubuntu-latest: FAILED (exit 3)']);
    expect(done.status).toBe(1);
  });

  test('never ran because the computer stopped before it: green run and exit 2, not a failed script', async () => {
    const done = await runTool(
      makeLab(),
      { script: 'true', on: 'linux,windows' },
      { stopsBefore: 'windows-latest' }
    );
    expect(done.run!.jobs[1].log).toContain('lane-runner.py');
    expect(done.results, done.stderr).toEqual([
      'RESULT ubuntu-latest: PASSED',
      'RESULT windows-latest: NOT CARRIED OUT',
    ]);
    expect(done.status).toBe(2);
    expect(done.run!.colour).toBe('success');
  });

  test('is missing from what GitHub reports: exit 2', async () => {
    const done = await runTool(makeLab(), { script: 'true', on: 'linux,mac' }, { forgets: 'macos-latest' });
    expect(done.results, done.stderr).toEqual([
      'RESULT ubuntu-latest: PASSED',
      'RESULT NOT CARRIED OUT: GitHub reported 1 of 2 jobs',
    ]);
    expect(done.status).toBe(2);
  });

  test('brings a built folder back from every computer, also when the script failed', async () => {
    const build = 'mkdir -p out/ui && echo built > out/ui/.hidden && echo page > out/ui/index.html';
    for (const [end, status] of [
      ['true', 0],
      ['exit 4', 1],
    ] as const) {
      const lab = makeLab();
      const done = await runTool(lab, { script: `${build}\n${end}`, on: 'linux,mac', keep: 'out/ui' });
      expect(done.status, done.stderr).toBe(status);
      const kept = fs.readdirSync(lab.logs).filter((name) => name.endsWith('-kept'));
      expect(kept.sort()).toEqual(['fu-lab-4711-macos-latest-kept', 'fu-lab-4711-ubuntu-latest-kept']);
      for (const folder of kept) {
        expect(done.stdout).toContain(path.join(lab.logs, folder));
        expect(fs.readFileSync(path.join(lab.logs, folder, 'index.html'), 'utf8')).toBe('page\n');
        expect(fs.readFileSync(path.join(lab.logs, folder, '.hidden'), 'utf8')).toBe('built\n');
      }
    }
  });

  test('ends 2 when it passed without the folder it was asked to keep, and 1 when it failed too', async () => {
    const passed = await runTool(makeLab(), { script: 'true', keep: 'out/ui' });
    expect(passed.stdout).toContain('KEPT ubuntu-latest: nothing, no artifact matches');
    expect(passed.results).toEqual(['RESULT ubuntu-latest: PASSED']);
    expect(passed.status).toBe(2);
    const failed = await runTool(makeLab(), { script: 'exit 4', keep: 'out/ui' });
    expect(failed.status).toBe(1);
    for (const keep of ['../secrets', '/etc', 'a b']) {
      const refused = await runTool(makeLab(), { script: 'true', keep });
      expect(refused.stderr).toContain('--keep takes a folder inside the checkout');
      expect(refused.status, keep).toBe(2);
      expect(refused.run).toBeUndefined();
    }
  });

  test('is refused with exit 2 and starts nothing while the checkout has uncommitted changes', async () => {
    const lab = makeLab();
    fs.appendFileSync(path.join(lab.checkout, '.github/workflows/push-ci.yml'), '\n');
    const done = await runTool(lab, { script: 'true' });
    expect(done.stderr).toContain('commit first');
    expect(done.status).toBe(2);
    expect(done.run).toBeUndefined();
    expect(branchesOf(lab)).toBe('');
  });
});

describe('an outdated run', () => {
  const warning =
    "Never cancel a run, not even an outdated one: GitHub mails the repository's owner about it. Leave it to run out.";

  test('is left to run out: the tool says so right under the address of every run it starts', async () => {
    for (const what of [{ script: 'true' }, 'push-ci'] as const) {
      const done = await runTool(makeLab(), what);
      const lines = done.stdout.split('\n');
      const address = lines.findIndex((line) => /\/actions\/runs\/\d+$/.test(line));
      expect(address, done.stderr).toBeGreaterThan(-1);
      expect(lines[address + 1]).toBe(warning);
    }
  });

  test('is left to run out: --help says so too', async () => {
    const done = await runChecked(tool, ['--help'], { env: { PATH: process.env.PATH ?? '' } });
    expect(done.stdout.replace(/\s+/g, ' ')).toContain(warning);
  });
});

describe('the workflows that start by themselves', () => {
  const another = (branches: string) =>
    [
      'name: Another',
      'on:',
      '  push:',
      `    branches: ${branches}`,
      'jobs:',
      '  work:',
      '    runs-on: ubuntu-latest',
      '    steps:',
      "      - run: 'true'",
      '',
    ].join('\n');

  test('refuses a commit whose own workflow would also start on the lane, before anything is pushed', async () => {
    const lab = addWorkflow(makeLab(), 'lab-start.yml', another("['**']"));
    const done = await runTool(lab, 'push-ci');
    expect(done.status, done.stdout).toBe(2);
    expect(done.stderr).toContain('GitHub would also start lab-start.yml of this commit on the lane');
    expect(done.run, 'nothing was pushed').toBeUndefined();
    expect(branchesOf(lab).split('\n').filter((ref) => ref.includes('/lane/'))).toEqual([]);
  });

  test('lets a workflow that starts only on main be, and runs as usual', async () => {
    const lab = addWorkflow(makeLab(), 'lab-main.yml', another('[main]'));
    const done = await runTool(lab, 'push-ci');
    expect(done.status, done.stderr).toBe(0);
    expect(done.results.filter((line) => !line.endsWith('PASSED'))).toEqual([]);
  });
});

describe('the rehearsal of Push CI', () => {
  const official = Bun.YAML.parse(pushCiSource) as AnyWorkflow;
  const officialJobs = Object.keys(official.jobs).filter((name) => name !== 'ci-gate');
  const officialComputers = officialJobs.flatMap((name) =>
    computersOf(name, official.jobs[name] as unknown as StandInWorkflow['jobs'][string]).map((computer) => computer.name)
  );
  const longerBuild = pushCiSource.replace(
    '    timeout-minutes: 45\n    name: build\n',
    '    timeout-minutes: 55\n    name: build\n'
  );

  test('holds every job of push-ci.yml unchanged on exactly the head, with the larger limit, and drops only the gate', async () => {
    const lab = makeLab();
    const done = await runTool(lab, 'push-ci');
    expect(officialJobs.length).toBeGreaterThan(5);
    expect(done.results, done.stderr).toEqual(officialComputers.map((name) => `RESULT ${name}: PASSED`));
    expect(done.status).toBe(0);
    const rehearsed = structuredClone(done.run!.workflow) as unknown as AnyWorkflow;
    expect(Object.keys(rehearsed.jobs)).toEqual(officialJobs);
    for (const [name, job] of Object.entries(rehearsed.jobs)) {
      expect(job['timeout-minutes'], name).toBe(350);
      expect(job['continue-on-error'], name).toBe(true);
      delete job['timeout-minutes'];
      delete job['continue-on-error'];
      const checkouts = job.steps.filter((step) => step.uses?.startsWith('actions/checkout@'));
      expect(checkouts.length, `${name} checks the head out`).toBeGreaterThan(0);
      for (const step of checkouts) {
        expect(step.with!.ref, name).toBe(lab.head);
        delete step.with!.ref;
      }
      const officialJob = structuredClone(official.jobs[name]);
      delete officialJob['timeout-minutes'];
      for (const step of officialJob.steps as unknown as { 'timeout-minutes'?: number }[]) {
        delete step['timeout-minutes'];
      }
      for (const step of job.steps as unknown as { 'timeout-minutes'?: number }[]) {
        delete step['timeout-minutes'];
      }
      expect(job, name).toEqual(officialJob);
    }
    expect(done.run!.workflow.on).toEqual({ push: { branches: [done.run!.branch] } });
    expect(done.run!.workflow.permissions).toEqual({ contents: 'read' });
  });

  test('every step of the rehearsal ends by a limit of its own, 120 minutes unless it asks for less', async () => {
    const done = await runTool(makeLab(), 'push-ci');
    expect(done.status, done.stderr).toBe(0);
    const rehearsed = done.run!.workflow as unknown as AnyWorkflow;
    let counted = 0;
    for (const [name, job] of Object.entries(rehearsed.jobs)) {
      const source = official.jobs[name];
      expect(job.steps.length, name).toBe(source.steps.length);
      job.steps.forEach((step, at) => {
        counted += 1;
        const own = (source.steps[at] as unknown as { 'timeout-minutes'?: number })['timeout-minutes'];
        expect(step['timeout-minutes'], `${name} step ${at}`).toBe(Math.min(own ?? 120, 120));
      });
      expect(job['timeout-minutes'], `${name} keeps the rehearsal limit`).toBe(350);
    }
    expect(counted, 'the whole workflow is covered').toBeGreaterThan(30);
  });

  test('a step that asks for more than 120 minutes is held to 120, and one that asks for less keeps its own', async () => {
    const edited = pushCiSource
      .replace('      - name: Checkout code\n', '      - name: Checkout code\n        timeout-minutes: 7\n')
      .replace(
        '      - name: Setup pinned Rust toolchain\n',
        '      - name: Setup pinned Rust toolchain\n        timeout-minutes: 400\n'
      );
    const done = await runTool(makeLab(edited), 'push-ci');
    expect(done.status, done.stderr).toBe(0);
    const steps = Object.values((done.run!.workflow as unknown as AnyWorkflow).jobs).flatMap(
      (job) => job.steps as unknown as { 'timeout-minutes'?: number }[]
    );
    expect(steps.filter((step) => step['timeout-minutes'] === 7).length, 'the small one stays').toBe(1);
    expect(steps.filter((step) => step['timeout-minutes'] === 400).length, 'none escapes 120').toBe(0);
    expect(steps.every((step) => (step['timeout-minutes'] ?? 0) > 0)).toBe(true);
    expect(steps.every((step) => (step['timeout-minutes'] ?? 0) <= 120)).toBe(true);
  });

  test('a job that fails leaves the run green and ends 1; one that never ran ends 2', async () => {
    const failed = await runTool(makeLab(), 'push-ci', { conclusions: { 'rust-native': 'failure' } });
    expect(failed.results.filter((line) => !line.endsWith('PASSED'))).toEqual(['RESULT rust-native: FAILED (exit 1)']);
    expect(failed.status).toBe(1);
    expect(failed.run!.colour).toBe('success');
    for (const conclusion of ['skipped', 'cancelled']) {
      const absent = await runTool(makeLab(), 'push-ci', { conclusions: { test: conclusion } });
      expect(absent.results.filter((line) => !line.endsWith('PASSED'))).toEqual(['RESULT test: NOT CARRIED OUT']);
      expect(absent.status, conclusion).toBe(2);
    }
  });

  test('one part of a job that GitHub does not report ends 2, and a matrix it cannot count is refused', async () => {
    const named = pushCiSource.replace(
      '\n  validate:\n',
      '\n  validate:\n    name: validate (${{ matrix.part }})\n    strategy:\n      matrix:\n        part: [one, two]\n'
    );
    const whole = await runTool(makeLab(named), 'push-ci');
    expect(whole.results.filter((line) => line.includes('validate')), whole.stderr).toEqual([
      'RESULT validate (one): PASSED',
      'RESULT validate (two): PASSED',
    ]);
    expect(whole.status).toBe(0);
    const partial = await runTool(makeLab(named), 'push-ci', { forgets: 'validate (two)' });
    const total = officialComputers.length + 1;
    expect(partial.results.at(-1)).toBe(`RESULT NOT CARRIED OUT: GitHub reported ${total - 1} of ${total} jobs`);
    expect(partial.status).toBe(2);
    for (const unreadable of [
      'include: ${{ fromJSON(vars.parts) }}',
      "part: ${{ fromJSON(github.ref == 'x' && '[one]' || '[one, two]') }}",
    ]) {
      const refused = await runTool(makeLab(named.replace('part: [one, two]', unreadable)), 'push-ci');
      expect(refused.stderr, unreadable).toContain('cannot count the matrix line');
      expect(refused.status, unreadable).toBe(2);
    }
    const doesNotLoad = await runTool(
      makeLab(named.replace('part: [one, two]', "part: [one, two]') }}")),
      'push-ci'
    );
    expect(doesNotLoad.stderr).toContain('push-ci.yml of this commit does not load as YAML');
    expect(doesNotLoad.status).toBe(2);
  });

  test('an include matrix counts one computer per entry', async () => {
    const named = pushCiSource.replace(
      '\n  validate:\n',
      '\n  validate:\n    name: validate (${{ matrix.name }})\n    strategy:\n      matrix:\n        include:\n          - name: one\n          - name: two\n          - name: three\n'
    );
    const whole = await runTool(makeLab(named), 'push-ci');
    expect(whole.results.filter((line) => line.includes('validate')), whole.stderr).toEqual([
      'RESULT validate (one): PASSED',
      'RESULT validate (two): PASSED',
      'RESULT validate (three): PASSED',
    ]);
    expect(whole.status).toBe(0);
  });

  test('the real push-ci.yml: every job gets the large limit and every own limit is found', async () => {
    const entries = Object.entries(official.jobs).filter(([name]) => name !== 'ci-gate');
    const minutes: Record<string, number> = {};
    const expected: string[] = [];
    for (const [key, job] of entries) {
      const limit = job['timeout-minutes'];
      expect(typeof limit, key).toBe('number');
      minutes[key] = (limit as number) + 2;
      for (const computer of computersOf(key, job as unknown as StandInWorkflow['jobs'][string])) {
        expected.push(`RESULT ${computer.name}: FAILED (took ${(limit as number) + 2} of ${limit} minutes)`);
      }
    }
    const done = await runTool(makeLab(), 'push-ci', { minutes });
    expect(done.results, done.stderr).toEqual(expected);
    expect(Object.keys(done.run!.workflow.jobs)).toEqual(entries.map(([key]) => key));
    for (const [key] of entries) {
      expect(done.run!.workflow.jobs[key]['timeout-minutes'], key).toBe(350);
    }
    expect(done.status).toBe(1);
  });

  test('judges a passed job against its own limit: within stays passed, past fails and ends 1', async () => {
    const within = await runTool(makeLab(longerBuild), 'push-ci', { minutes: { build: 40 } });
    expect(within.results.filter((line) => line.includes('build'))).toEqual(['RESULT build: PASSED']);
    expect(within.stdout).not.toContain('CLOSE TO ITS LIMIT');
    expect(within.status).toBe(0);
    const over = await runTool(makeLab(longerBuild), 'push-ci', { minutes: { build: 57 } });
    expect(over.results.filter((line) => line.includes('build'))).toEqual([
      'RESULT build: FAILED (took 57 of 55 minutes)',
    ]);
    expect(over.status).toBe(1);
  });

  test('a job that failed and ran past its limit stays failed with exit 1', async () => {
    const done = await runTool(makeLab(longerBuild), 'push-ci', {
      conclusions: { build: 'failure' },
      minutes: { build: 57, test: 27 },
    });
    expect(done.results.filter((line) => line.startsWith('RESULT build:'))).toEqual([
      'RESULT build: FAILED (exit 1)',
    ]);
    expect(done.results.filter((line) => line.startsWith('RESULT test:'))).toEqual([
      'RESULT test: FAILED (took 27 of 20 minutes)',
    ]);
    expect(done.status).toBe(1);
  });

  test('a passed job past 80 percent of its limit says so and still passes', async () => {
    const edge = await runTool(makeLab(longerBuild), 'push-ci', { minutes: { build: 44 } });
    expect(edge.stdout).not.toContain('CLOSE TO ITS LIMIT');
    expect(edge.status).toBe(0);
    const done = await runTool(makeLab(longerBuild), 'push-ci', { minutes: { build: 47 } });
    expect(done.results.filter((line) => line.includes('build'))).toEqual(['RESULT build: PASSED']);
    expect(done.stdout.split('\n').filter((line) => line.startsWith('CLOSE TO ITS LIMIT'))).toEqual([
      'CLOSE TO ITS LIMIT build: 47 of 55 minutes',
    ]);
    expect(done.status).toBe(0);
  });

  test('a matrix job uses the limit of its job name', async () => {
    const done = await runTool(makeLab(), 'push-ci', { minutes: { 'rust-tests': 47 } });
    expect(done.results.filter((line) => line.startsWith('RESULT rust-tests'))).toEqual([
      'RESULT rust-tests (1): FAILED (took 47 of 45 minutes)',
      'RESULT rust-tests (2): FAILED (took 47 of 45 minutes)',
    ]);
    expect(done.status).toBe(1);
  });

  test('refuses a push-ci.yml with a job that has no timeout-minutes line', async () => {
    const lab = makeLab(pushCiSource.replace('    timeout-minutes: 5\n    name: landed\n', '    name: landed\n'));
    const done = await runTool(lab, 'push-ci');
    expect(done.stderr).toContain('changed its shape');
    expect(done.stderr).toContain('timeout-minutes');
    expect(done.status).toBe(2);
    expect(done.run).toBeUndefined();
    expect(branchesOf(lab)).toBe('');
  });

  test('--push-ci help says the jobs run with a larger limit and gh-test judges the limit itself', async () => {
    const done = await runChecked(tool, ['--help'], { env: { PATH: process.env.PATH ?? '' } });
    const help = done.stdout.replace(/\s+/g, ' ');
    expect(help).toContain('larger limit');
    expect(help).toContain('gh-test judges the limit itself');
  });

  test('a job written after the gate is rehearsed too', async () => {
    const late = `${pushCiSource.trimEnd()}\n\n${pushCiSource
      .slice(pushCiSource.indexOf('\n  validate:\n') + 1, pushCiSource.indexOf('\n  build:\n') + 1)
      .replaceAll('validate', 'late')}`;
    const done = await runTool(makeLab(late), 'push-ci');
    expect(done.results, done.stderr).toEqual([...officialComputers, 'late'].map((name) => `RESULT ${name}: PASSED`));
  });

  test('refuses a push-ci.yml whose settings it would lose', async () => {
    const lab = makeLab(pushCiSource.replace('\njobs:\n', "\nenv:\n  CARGO_INCREMENTAL: '0'\n\njobs:\n"));
    const done = await runTool(lab, 'push-ci');
    expect(done.stderr).toContain('changed its shape');
    expect(done.status).toBe(2);
    expect(branchesOf(lab)).toBe('');
  });
});

const CLOCK_AHEAD = `name: Clock ahead

on:
  workflow_dispatch:

permissions:
  contents: read

concurrency:
  group: clock-ahead-$\{\{ github.ref \}\}
  cancel-in-progress: false

jobs:
  build:
    runs-on: ubuntu-latest
    timeout-minutes: 45
    steps:
      - name: Checkout code
        uses: actions/checkout@v7
        with:
          persist-credentials: false
      - name: Build the dashboard the page tests read
        run: echo built

  ask:
    needs: [build]
    runs-on: ubuntu-latest
    name: clock-ahead ($\{\{ matrix.name \}\})
    timeout-minutes: 55
    strategy:
      fail-fast: false
      matrix:
        include:
          - name: workspace 1/2
            slug: workspace-1
            part: workspace
            worker: 1/2
          - name: workspace 2/2
            slug: workspace-2
            part: workspace
            worker: 2/2
          - name: scanner
            slug: scanner
            part: scanner
            worker: 1/1
          - name: js
            slug: js
            part: js
            worker: 1/1
    steps:
      - name: Checkout code
        uses: actions/checkout@v7
        with:
          persist-credentials: false
      - name: Ask whether a test goes red in the next 45 days
        run: echo "asked $\{\{ matrix.slug \}\}"

  report:
    needs: [ask]
    runs-on: ubuntu-latest
    timeout-minutes: 10
    strategy:
      matrix:
        os: [ubuntu-latest]
    steps:
      - name: Checkout code
        uses: actions/checkout@v7
        with:
          persist-credentials: false
      - name: Say the names it found, and how many tests it asked
        run: echo "CLOCK_AHEAD_REPORT 0 named, asked 9151 tests"
`;

describe('the clock-ahead check the release calls', () => {
  test('the four halves and the report are asked on their own computers, and the answer is printed', async () => {
    const lab = makeLab();
    addWorkflow(lab, 'clock-ahead.yml', CLOCK_AHEAD);
    const done = await runTool(lab, 'clock-ahead');
    expect(done.status, done.stderr).toBe(0);
    expect(done.results).toEqual([
      'RESULT build: PASSED',
      'RESULT clock-ahead (workspace 1/2): PASSED',
      'RESULT clock-ahead (workspace 2/2): PASSED',
      'RESULT clock-ahead (scanner): PASSED',
      'RESULT clock-ahead (js): PASSED',
      'RESULT report: PASSED',
    ]);
    expect(done.stdout).toContain('CLOCK_AHEAD_REPORT 0 named, asked 9151 tests');
    expect(branchesOf(lab)).toBe('');
  });

  test('a half that fails ends 1 and the answer is still read', async () => {
    const lab = makeLab();
    addWorkflow(lab, 'clock-ahead.yml', CLOCK_AHEAD);
    const done = await runTool(lab, 'clock-ahead', { conclusions: { ask: 'failure' } });
    expect(done.status).toBe(1);
    expect(done.results).toContain('RESULT clock-ahead (js): FAILED (exit 1)');
  });

  test('a clock-ahead check that starts by itself is refused, and one file at a time is asked', async () => {
    const lab = makeLab();
    addWorkflow(lab, 'clock-ahead.yml', CLOCK_AHEAD.replace('on:\n  workflow_dispatch:', "on:\n  push:\n    branches: ['main']"));
    const done = await runTool(lab, 'clock-ahead');
    expect(done.status, done.stderr).toBe(2);
    expect(done.stderr).toContain('is started by hand only');
    expect(branchesOf(lab)).toBe('');
    const script = path.join(lab.root, 'lane.sh');
    fs.writeFileSync(script, 'true');
    const both = await runChecked(tool, ['fu-lab', '--logs', lab.logs, '--clock-ahead', script], {
      cwd: lab.checkout,
      allowFailure: true,
      env: { PATH: `${path.join(lab.root, 'bin')}:${process.env.PATH}`, HOME: lab.root },
    });
    expect(both.status).toBe(2);
    expect(both.stderr).toContain('give one of a script, --push-ci or --clock-ahead');
  });
});

describe('which pushes start a workflow', () => {
  const startedByPush = (sources: Record<string, string>) =>
    Object.fromEntries(
      Object.entries(sources)
        .map(([file, source]) => {
          try {
            return [file, (Bun.YAML.parse(source) as AnyWorkflow).on] as const;
          } catch {
            return [file, { push: null }] as const;
          }
        })
        .filter(([, on]) => 'push' in on)
        .map(([file, on]) => [file, on.push?.branches ?? 'every branch'])
    );
  const sources = Object.fromEntries(
    fs
      .readdirSync(workflowDirectory)
      .filter((file) => /\.ya?ml$/.test(file))
      .sort()
      .map((file) => [file, fs.readFileSync(path.join(workflowDirectory, file), 'utf8')])
  );
  const allowed = {
    'breaking-change-guard.yml': ['main'],
    'ci-request.yml': ['ci/**'],
    'docs-parity.yml': ['main'],
    'push-ci.yml': ['main'],
  };

  test('only main and the bot request route do; a worker branch starts nothing by itself', () => {
    expect(startedByPush(sources)).toEqual(allowed);
  });

  test('a workflow left behind by a worker is caught, one without a push trigger is not', () => {
    const lane = "on:\n  push:\n    branches: ['lane/fu-x']\njobs: {}\n";
    expect(startedByPush({ ...sources, 'lane-fu-x.yml': lane })).not.toEqual(allowed);
    expect(startedByPush({ ...sources, 'any.yml': 'on:\n  push:\njobs: {}\n' })).not.toEqual(allowed);
    expect(startedByPush({ ...sources, 'nightly.yml': 'on:\n  workflow_dispatch:\njobs: {}\n' })).toEqual(allowed);
  });

  test('a workflow that does not parse counts as one that would start, never as one that would not', () => {
    const broken = 'on:\n  push:\njobs: [\n';
    expect(startedByPush({ ...sources, 'broken.yml': broken })).not.toEqual(allowed);
  });
});

describe('a rehearsal refuses a workflow it would then break', () => {
  const refused = (done: Outcome) => {
    expect(done.status, done.stdout).toBe(2);
    expect(done.run, 'nothing was pushed').toBeUndefined();
    expect(done.stderr.trim().split('\n'), 'one line').toHaveLength(1);
  };
  const shapes: [string, (source: string) => string][] = [
    [
      'a step whose first key is timeout-minutes',
      (source) =>
        source.replace(
          '      - name: Checkout code\n',
          '      - timeout-minutes: 5\n        name: Checkout code\n'
        ),
    ],
    [
      'needs written as a block list',
      (source) => source.replace('    needs: [landed]\n', '    needs:\n      - landed\n'),
    ],
    [
      'a job key after steps',
      (source) =>
        source.replace(
          '      - name: Checkout code\n        uses: actions/checkout@',
          '      - name: Checkout code\n        uses: actions/checkout@'
        ) +
        '\n  tail-job:\n    runs-on: ubuntu-latest\n    timeout-minutes: 5\n    name: tail-job\n    steps:\n      - name: Checkout code\n        uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7\n        with:\n          persist-credentials: false\n    env:\n      AFTER: \'1\'\n',
    ],
    [
      'a limit written as an expression',
      (source) => source.replace(/^ {8}timeout-minutes: \d+$/m, '        timeout-minutes: ${{ 5 }}'),
    ],
  ];

  for (const [what, craft] of shapes) {
    test(`refuses ${what} before anything is pushed`, async () => {
      const crafted = craft(pushCiSource);
      expect(crafted, what).not.toBe(pushCiSource);
      const done = await runTool(makeLab(crafted), 'push-ci');
      refused(done);
    });
  }

  test('refuses a workflow of the commit that does not parse, with its own sentence', async () => {
    const lab = addWorkflow(makeLab(), 'broken.yml', 'on:\n  push:\njobs: [\n');
    const done = await runTool(lab, { script: 'echo "lane-result-00000000: 0"' });
    expect(done.status, done.stdout).toBe(2);
    expect(done.stderr).toContain('does not load as YAML');
    expect(done.stderr).toContain('broken.yml');
    expect(done.run, 'nothing was pushed').toBeUndefined();
  });
});
