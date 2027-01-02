import { spawnSync } from 'node:child_process';
import * as fs from 'node:fs';
import * as path from 'node:path';

type Step = { name?: string; uses?: string; run?: string; with?: Record<string, string> };
type Job = {
  name?: string;
  'continue-on-error'?: boolean;
  strategy?: { matrix?: Record<string, string[] | string> };
  steps: Step[];
};
export type StandInWorkflow = {
  name: string;
  on: { push: { branches: string[] } };
  permissions?: Record<string, string>;
  jobs: Record<string, Job>;
};
export type StandInPlan = {
  conclusions?: Record<string, string>;
  stopsBefore?: string;
  forgets?: string;
  minutes?: Record<string, number>;
};
export type StandInRun = {
  colour: 'success' | 'failure';
  branch: string;
  commit: string;
  workflow: StandInWorkflow;
  jobs: {
    databaseId: number;
    name: string;
    conclusion: string;
    log: string;
    startedAt: string;
    completedAt: string;
  }[];
};

const RUN_ID = 4711;
const state = process.env.STAND_IN_STATE ?? '';
const bare = process.env.STAND_IN_REMOTE ?? '';
const words = process.argv.slice(2);

function git(...args: string[]): string {
  const done = spawnSync('git', args, { encoding: 'utf8' });
  if (done.status !== 0) throw new Error(`git ${args.join(' ')}: ${done.stderr}`);
  return done.stdout.trim();
}

function logLine(job: string, step: string, text: string): string {
  return `${job}\t${step}\t2026-12-23T15:00:00.0000000Z ${text}`;
}

export function computersOf(key: string, job: Job): { name: string; os?: string }[] {
  const matrix = job.strategy?.matrix ?? {};
  const included = matrix['include'] as unknown as Record<string, string>[] | undefined;
  let picks: Record<string, string>[] = included ? included.map((entry) => ({ ...entry })) : [{}];
  for (const [axis, values] of included ? [] : Object.entries(matrix)) {
    const listed: string[] =
      typeof values === 'string' ? JSON.parse(values.match(/ \|\| '(\[.*\])'\) \}\}$/)![1]) : values;
    picks = picks.flatMap((pick) => listed.map((value) => ({ ...pick, [axis]: value })));
  }
  return picks.map((pick) => ({
    name: (job.name ?? key).replace(/\$\{\{ matrix\.([\w-]+) \}\}/g, (_, axis: string) => pick[axis]),
    os: pick.os,
  }));
}

function carryOut(plan: StandInPlan): StandInRun {
  const branch = git('-C', bare, 'for-each-ref', '--format=%(refname:short)', 'refs/heads/lane');
  const commit = git('-C', bare, 'rev-parse', `refs/heads/${branch}`);
  const checkout = path.join(state, 'checkout');
  git('clone', '--quiet', '--branch', branch, bare, checkout);
  const file = path.join(checkout, '.github/workflows', `${branch.replaceAll('/', '-')}.yml`);
  const workflow = Bun.YAML.parse(fs.readFileSync(file, 'utf8')) as StandInWorkflow;
  const jobs: StandInRun['jobs'] = [];
  for (const [key, job] of Object.entries(workflow.jobs)) {
    for (const { name, os } of computersOf(key, job)) {
      const planned = plan.conclusions?.[key];
      const lines: string[] = [];
      let conclusion = planned ?? 'success';
      if (os !== undefined && conclusion === 'success') {
        for (const step of job.steps.filter((candidate) => candidate.run)) {
          const label = step.name ?? 'run';
          for (const line of step.run!.trimEnd().split('\n')) lines.push(logLine(name, label, line));
          if (plan.stopsBefore === os) {
            conclusion = 'failure';
            break;
          }
          const done = spawnSync('bash', ['-e', '-c', step.run!], {
            cwd: checkout,
            encoding: 'utf8',
            env: { ...process.env, GITHUB_STEP_SUMMARY: path.join(state, 'summary.md') },
          });
          for (const line of `${done.stdout}${done.stderr}`.trimEnd().split('\n')) {
            lines.push(logLine(name, label, line));
          }
          if (done.status !== 0) conclusion = 'failure';
        }
        for (const step of job.steps.filter((candidate) => candidate.uses?.startsWith('actions/upload-artifact@'))) {
          const folder = path.join(checkout, step.with!.path);
          const artifact = step.with!.name.replace('${{ matrix.os }}', os);
          if (fs.existsSync(folder)) fs.cpSync(folder, path.join(state, 'artifacts', artifact), { recursive: true });
        }
      }
      if (plan.forgets !== name) {
        const startedAt = '2026-12-23T15:00:00Z';
        const minutes = plan.minutes?.[key] ?? plan.minutes?.[name] ?? 1;
        const completedAt = new Date(Date.parse(startedAt) + minutes * 60_000).toISOString().replace('.000Z', 'Z');
        jobs.push({
          databaseId: jobs.length + 1,
          name,
          conclusion,
          log: `${lines.join('\n')}\n`,
          startedAt,
          completedAt,
        });
      }
    }
  }
  const red = Object.entries(workflow.jobs).some(([key, job]) => {
    const names = computersOf(key, job).map((computer) => computer.name);
    return (
      job['continue-on-error'] !== true &&
      jobs.some((done) => names.includes(done.name) && !['success', 'skipped'].includes(done.conclusion))
    );
  });
  return { colour: red ? 'failure' : 'success', branch, commit, workflow, jobs };
}

if (import.meta.main) {
  const record = path.join(state, 'run.json');
  if (words[0] === 'run' && words[1] === 'list') {
    const plan = JSON.parse(process.env.STAND_IN_PLAN ?? '{}') as StandInPlan;
    const run = carryOut(plan);
    fs.writeFileSync(record, JSON.stringify(run));
    console.log(JSON.stringify([{ databaseId: RUN_ID, headSha: run.commit, workflowName: run.workflow.name }]));
  } else if (words[0] === 'run' && words[1] === 'view') {
    const run = JSON.parse(fs.readFileSync(record, 'utf8')) as StandInRun;
    const job = words.includes('--job') ? words[words.indexOf('--job') + 1] : undefined;
    if (job === undefined) {
      const jobs = run.jobs.map(({ databaseId, name, conclusion, startedAt, completedAt }) => ({
        databaseId,
        name,
        conclusion,
        startedAt,
        completedAt,
      }));
      console.log(JSON.stringify({ status: 'completed', conclusion: run.colour, jobs }));
    } else {
      process.stdout.write(run.jobs.find((candidate) => String(candidate.databaseId) === job)!.log);
    }
  } else if (words[0] === 'run' && words[1] === 'download') {
    const artifact = words[words.indexOf('-n') + 1];
    const kept = path.join(state, 'artifacts', artifact);
    if (fs.existsSync(kept)) {
      fs.cpSync(kept, words[words.indexOf('-D') + 1], { recursive: true });
    } else {
      console.error('no artifact matches any of the names or patterns provided');
      process.exitCode = 1;
    }
  } else {
    console.error(`the stand-in for gh does not know: ${words.join(' ')}`);
    process.exitCode = 1;
  }
}
