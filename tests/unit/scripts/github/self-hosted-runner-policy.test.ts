import { describe, expect, test } from 'bun:test';
import * as fs from 'node:fs';
import * as path from 'node:path';

const workflowDirectory = path.resolve(import.meta.dir, '../../../../.github/workflows');
const forkSafeWorkflows = new Set(['breaking-change-guard.yml']);
const hostedRunner = /^\s*runs-on: (ubuntu|windows)-latest\s*$/m;
const hostedMacRunner = /^\s*runs-on: macos-(?:latest|\d+)\s*$/m;
const pinnedCheckout = '3d3c42e5aac5ba805825da76410c181273ba90b1';
const pinnedUploadArtifact = 'cf430e030ddbb5b0abf93d22962f4752f3646cd9';
const actionDirectory = path.resolve(import.meta.dir, '../../../../.github/actions');

function readWorkflow(file: string) {
  return fs.readFileSync(path.join(workflowDirectory, file), 'utf8');
}

function activeWorkflowFiles() {
  return fs.readdirSync(workflowDirectory).filter((file) => /\.ya?ml$/.test(file));
}

function withoutComments(workflow: string) {
  return workflow.replace(/^\s*#.*$/gm, '');
}

function neverRunsOnPullRequests(condition: string) {
  const otherEventOnly =
    /^\(?github\.event_name == '(?:push|workflow_dispatch|schedule)'(?: && [\w.]+ [!=]= '[^'|]*')*\)?$/;
  return condition.split('||').every((alternative) => otherEventOnly.test(alternative.trim()));
}

function jobBlocks(workflow: string) {
  const jobs = workflow.slice(workflow.indexOf('\njobs:\n') + '\njobs:\n'.length);
  return [...jobs.matchAll(/^ {2}([\w-]+):\s*\n([\s\S]*?)(?=^ {2}[\w-]+:\s*\n|$(?![\s\S]))/gm)].map(
    ([, name, source]) => ({ name, source })
  );
}

type Job = {
  'timeout-minutes'?: number;
  if?: string;
  steps?: { uses?: string; with?: Record<string, unknown> }[];
};

type ParsedWorkflow = {
  jobs: Record<string, Job>;
  on?: Record<string, unknown>;
};

function parsedWorkflow(file: string) {
  const parsed = Bun.YAML.parse(readWorkflow(file)) as ParsedWorkflow;
  const triggers = (parsed.on ??
    (parsed as unknown as Record<string, unknown>)['true']) as Record<string, unknown> | undefined;
  return { ...parsed, on: triggers ?? {} };
}

function triggerEvents(parsed: ParsedWorkflow): string[] {
  return Object.keys(parsed.on ?? {});
}

function actionFiles() {
  return fs
    .readdirSync(actionDirectory, { withFileTypes: true })
    .filter((entry) => entry.isDirectory())
    .map((entry) => path.join(actionDirectory, entry.name, 'action.yml'));
}

describe('workflow execution safety', () => {
  test('pins every external action to a full commit SHA', () => {
    const sources = [
      ...activeWorkflowFiles().map((file) => [file, readWorkflow(file)] as const),
      ...actionFiles().map((file) => [path.basename(path.dirname(file)), fs.readFileSync(file, 'utf8')] as const),
    ];
    for (const [file, source] of sources) {
      for (const [, reference] of withoutComments(source).matchAll(/^\s*(?:-\s+)?uses:\s+(\S+)/gm)) {
        if (reference.startsWith('./')) continue;
        expect(reference, `${file} must pin ${reference} by commit SHA`).toMatch(/@[0-9a-f]{40}$/);
      }
    }
  });

  test('bounds every job and keeps no checkout credential', () => {
    for (const file of activeWorkflowFiles()) {
      const { jobs } = parsedWorkflow(file);
      for (const [name, job] of Object.entries(jobs)) {
        expect(job['timeout-minutes'], `${file}:${name} needs timeout-minutes`).toBeGreaterThan(0);
        expect(job['timeout-minutes'], `${file}:${name} must fail a hang in under an hour`).toBeLessThan(60);
        for (const step of job.steps ?? []) {
          if (!step.uses?.startsWith('actions/checkout@')) continue;
          expect(step.with?.['persist-credentials'], `${file}:${name} checkout`).toBe(false);
        }
      }
    }
  });

  test('runs every job on a GitHub-hosted runner', () => {
    const workflowFiles = activeWorkflowFiles();
    expect(workflowFiles.length).toBeGreaterThan(0);

    for (const file of workflowFiles) {
      const workflow = withoutComments(readWorkflow(file));
      const jobs = jobBlocks(workflow);
      expect(jobs.length, `${file} must expose its jobs to the safety check`).toBeGreaterThan(0);
      expect(workflow, `${file} must not need a self-hosted machine`).not.toContain('self-hosted');

      for (const { name, source } of jobs) {
        if (file === 'bar-release.yml') {
          expect(source, `${file}:${name} must run on a GitHub-hosted macOS image`).toMatch(
            hostedMacRunner
          );
          continue;
        }
        const pushCiOtherRunners: Record<string, string> = {
          'windows-tests': 'windows-latest',
          'windows-store-tests': 'windows-latest',
          'windows-agent-tests': 'windows-latest',
          'windows-native-tests': 'windows-latest',
          'mac-tests': 'macos-latest',
          'mac-tray-checks': 'macos-latest',
          'windows-tray-checks': 'windows-latest',
        };
        const runner = file === 'push-ci.yml' && pushCiOtherRunners[name]
          ? pushCiOtherRunners[name]
          : 'ubuntu-latest';
        expect(source, `${file}:${name} must use ${runner}`).toMatch(
          new RegExp(`^\\s*runs-on: ${runner}\\s*$`, 'm')
        );
      }
    }
  });

  test('each PR job that executes checked-out source keeps its trusted-author gate', () => {
    const trustedAuthorGate =
      'contains(fromJSON(\'["COLLABORATOR","MEMBER","OWNER"]\'), github.event.pull_request.author_association)';

    for (const file of activeWorkflowFiles()) {
      const parsed = parsedWorkflow(file);
      const workflow = withoutComments(readWorkflow(file));
      const events = triggerEvents(parsed);
      expect(
        events.includes('pull_request_target'),
        `${file} must be inspected by parsed triggers`
      ).toBe(events.includes('pull_request_target'));
      if (events.includes('pull_request_target')) {
        expect(workflow, `${file} must not check out source with pull_request_target`).not.toMatch(
          /^\s*uses: actions\/checkout@/m
        );
      }
      if (!events.includes('pull_request') || forkSafeWorkflows.has(file)) continue;

      for (const [name, job] of Object.entries(parsed.jobs)) {
        const checksOut = (job.steps ?? []).some((candidate) => candidate.uses?.startsWith('actions/checkout@'));
        if (!checksOut) continue;
        const condition = String(job.if ?? '');
        if (neverRunsOnPullRequests(condition)) continue;
        expect(condition, `${file}:${name} must gate checkout in its parsed if field`).toContain(
          trustedAuthorGate
        );
        expect(condition, `${file}:${name} must still run on non-PR events`).toContain(
          "github.event_name != 'pull_request'"
        );
      }
    }
  });

  test('only a condition that names other events in every alternative counts as never running on pull requests', () => {
    const dispatch = "github.event_name == 'workflow_dispatch'";
    const branchPush = "(github.event_name == 'push' && github.ref != 'refs/heads/main')";
    for (const condition of [dispatch, branchPush, `${dispatch} || ${branchPush}`]) {
      expect(neverRunsOnPullRequests(condition), condition).toBe(true);
    }
    for (const condition of [
      '',
      'always()',
      "github.event_name == 'pull_request'",
      "github.event_name != 'push'",
      `!${branchPush}`,
      `${dispatch} || github.event_name == 'pull_request'`,
      `${dispatch} || github.ref != 'refs/heads/main'`,
      `${dispatch} == false`,
    ]) {
      expect(neverRunsOnPullRequests(condition), condition).toBe(false);
    }
  });

  test('the universal Compose guard parses the contract without running untrusted source', () => {
    const workflow = withoutComments(readWorkflow('breaking-change-guard.yml'));

    expect(workflow).toContain('persist-credentials: false');
    expect(workflow.match(/^\s*uses: (.+)$/gm)).toEqual([
      `        uses: actions/checkout@${pinnedCheckout} # v7`,
    ]);
    expect(workflow).not.toMatch(
      /\b(?:bun|npm|yarn|pnpm|cargo|wasm-pack|node|python\d*|bash|sh|curl|wget)\s/
    );
    expect(workflow).toContain('OLD_RAW=$(service_field_value "$BASE_COMPOSE" ccs image)');
    expect(workflow).toContain('NEW_RAW=$(service_field_value docker/compose.yaml ccs image)');
    expect(workflow).toContain('has_service_network_effective_name docker/compose.yaml ccs ccs-net');
    expect(workflow).toContain('OLD_CN=$(service_field_value "$BASE_COMPOSE" ccs container_name');
  });

  test('manual Mac packaging checks out the fork default branch without publishing access', () => {
    const workflow = withoutComments(readWorkflow('bar-release.yml'));
    const triggers = workflow.split('\npermissions:')[0];
    const packageJob = jobBlocks(workflow).find(({ name }) => name === 'package');

    expect(triggers).toMatch(/^ {2}workflow_dispatch:/m);
    expect(triggers).not.toMatch(/^ {2}(?:push|pull_request(?:_target)?|release|schedule):/m);
    expect(packageJob).toBeDefined();
    expect(packageJob!.source.split('\n    steps:')[0]).toContain(
      "github.repository == 'sittingmongoose/ai-account-center' && github.ref_name == github.event.repository.default_branch"
    );
    expect(workflow).toContain('ref: ${{ github.sha }}');
    expect(workflow).toContain('persist-credentials: false');
    expect(workflow).toContain('permissions:\n  contents: read');
    expect(workflow).not.toMatch(/^\s*[\w-]+:\s*write\s*$/m);
    expect(workflow).not.toMatch(/secrets\.|create-github-app-token|PAT_TOKEN/);
    expect(workflow).not.toMatch(
      /action-gh-release|build-push-action|\bgh release\b|\b(?:npm|bun) publish\b|\bdocker\s+(?:buildx\s+)?push\b|\bwrangler\b|\bgit push\b/
    );
    expect(workflow).toContain(`uses: actions/upload-artifact@${pinnedUploadArtifact} # v7`);
    expect(workflow).toContain('path: macos-bar/dist/AI-Account-Center.app.zip');
  });

  test('the hosted Mac packaging job states the toolchain it needs and holds no credentials', () => {
    const workflow = withoutComments(readWorkflow('bar-release.yml'));
    const packageJob = jobBlocks(workflow).find(({ name }) => name === 'package');

    expect(packageJob).toBeDefined();
    const jobSettings = packageJob!.source.split('\n    steps:')[0];
    const steps = packageJob!.source.split('\n    steps:')[1] ?? '';

    expect(jobSettings).toContain('timeout-minutes:');
    expect(steps).toContain('xcode-select --switch');
    expect(steps).toContain('XCODE_MINIMUM_MAJOR');
    expect(steps).toContain('MACOS_MINIMUM_MAJOR');
    expect(workflow).toContain('CCS_BAR_SIGNING: adhoc');
    expect(workflow).not.toMatch(/notarytool|CCS_BAR_SIGN_IDENTITY|MACOS_CERTIFICATE/);
  });
});
