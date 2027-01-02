import { describe, expect, test } from 'bun:test';
import * as fs from 'node:fs';
import * as path from 'node:path';

const repoRoot = path.resolve(import.meta.dir, '../../../..');
const workflowDirectory = path.join(repoRoot, '.github/workflows');
const source = fs.readFileSync(path.join(workflowDirectory, 'clock-ahead.yml'), 'utf8');

type Step = {
  name?: string;
  uses?: string;
  run?: string;
  if?: string;
  with?: Record<string, unknown>;
};
type Job = {
  needs?: string[];
  name?: string;
  'runs-on'?: string;
  'timeout-minutes'?: number;
  strategy?: { matrix?: { include?: Record<string, string>[] } };
  steps: Step[];
};
type Workflow = {
  on: Record<string, unknown>;
  permissions?: Record<string, string>;
  concurrency?: Record<string, unknown>;
  jobs: Record<string, Job>;
};

const workflow = Bun.YAML.parse(source) as Workflow;
const jobs = workflow.jobs;
const runLines = (job: Job) =>
  job.steps
    .flatMap((step) => (step.run ?? '').split('\n'))
    .map((line) => line.trim())
    .filter(Boolean);

describe('the clock-ahead check', () => {
  test('is started by hand only, so no push and no rehearsal pays for it', () => {
    expect(Object.keys(workflow.on)).toEqual(['workflow_dispatch']);
    expect(workflow.permissions).toEqual({ contents: 'read' });
    expect(workflow.concurrency).toBeDefined();
    const pushCi = Bun.YAML.parse(
      fs.readFileSync(path.join(workflowDirectory, 'push-ci.yml'), 'utf8')
    ) as Workflow;
    expect(Object.keys(pushCi.jobs)).not.toContain('clock-ahead');
    expect(pushCi.jobs['ci-gate'].needs).not.toContain('clock-ahead');
  });

  test('the four halves run on four computers beside each other, each inside the hour', () => {
    const ask = jobs['ask'];
    expect(ask['runs-on']).toBe('ubuntu-latest');
    expect(ask.strategy?.matrix?.include).toEqual([
      { name: 'workspace 1/2', slug: 'workspace-1', part: 'workspace', worker: '1/2' },
      { name: 'workspace 2/2', slug: 'workspace-2', part: 'workspace', worker: '2/2' },
      { name: 'scanner', slug: 'scanner', part: 'scanner', worker: '1/1' },
      { name: 'js', slug: 'js', part: 'js', worker: '1/1' },
    ]);
    expect(ask.name).toBe('clock-ahead (${{ matrix.name }})');
    expect(ask['timeout-minutes']).toBeGreaterThan(0);
    expect(ask['timeout-minutes']!).toBeLessThan(60);
    expect(runLines(ask)).toContain(
      'bash scripts/github/clock-ahead --part ${{ matrix.part }} --worker ${{ matrix.worker }} --report clock-ahead-${{ matrix.slug }}.json'
    );
    const keep = ask.steps.find((step) => step.name === 'Keep the answer');
    expect(String(keep?.uses)).toStartWith('actions/upload-artifact@');
    expect(keep?.with?.path).toBe('clock-ahead-${{ matrix.slug }}.json');
  });

  test('every half is given the built dashboard and the processes the restart tests number', () => {
    const ask = jobs['ask'];
    expect(ask.steps.filter((step) => step.uses === './.github/actions/built-dist').length).toBe(1);
    const sysctl = ask.steps.find((step) => (step.run ?? '').includes('apparmor_restrict_unprivileged_userns'));
    expect(sysctl?.if).toBe("${{ matrix.part == 'workspace' }}");
    const build = jobs['build'];
    expect(runLines(build)).toContain('bun run build:all');
    const upload = build.steps.find((step) => String(step.uses).startsWith('actions/upload-artifact@'));
    expect(upload?.with?.name).toBe('dist');
    expect(jobs['ask'].needs).toEqual(['build']);
  });

  test('the report says the names it found or 0 named, and how many tests it asked', () => {
    const report = jobs['report'];
    expect(report.needs).toEqual(['ask']);
    const fetch = report.steps.find((step) => String(step.uses).startsWith('actions/download-artifact@'));
    expect(fetch?.with?.pattern).toBe('clock-ahead-*');
    const say = runLines(report).join('\n');
    expect(say).toContain('couldNotAsk');
    expect(say).toContain('CLOCK_AHEAD_REPORT 0 named');
    expect(say).toContain('asked {asked} tests');
    expect(report.steps.every((step) => String(step.uses).startsWith('actions/') || step.run !== undefined)).toBe(
      true
    );
  });

  test('the tool the release runs calls it on any branch, and every job keeps its own limit', () => {
    const tool = fs.readFileSync(path.join(repoRoot, 'scripts/github/gh-test'), 'utf8');
    expect(tool).toContain('--clock-ahead');
    expect(tool).toContain('clock-ahead.yml');
    for (const [key, job] of Object.entries(jobs)) {
      expect(job['timeout-minutes'], `${key} keeps its own limit`).toBeGreaterThan(0);
      for (const step of job.steps) {
        expect(step.name, `${key} names every step`).toBeTruthy();
      }
      const checkout = job.steps.find((step) => String(step.uses).startsWith('actions/checkout@'));
      expect(checkout?.with, `${key} lets the tool pin its checkout`).toHaveProperty('persist-credentials', false);
    }
  });
});
