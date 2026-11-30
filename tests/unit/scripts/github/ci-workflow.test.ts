import { describe, expect, test } from 'bun:test';
import * as fs from 'node:fs';
import * as path from 'node:path';

function resolvePath(relativePath: string) {
  return path.resolve(import.meta.dir, relativePath);
}

/** One job's source, so an order asserted below is order inside that job, not anywhere in the file. */
function jobBlock(workflow: string, name: string) {
  const jobs = workflow.slice(workflow.indexOf('\njobs:\n') + '\njobs:\n'.length);
  const match = jobs.match(
    new RegExp(`^ {2}${name}:\\s*\\n([\\s\\S]*?)(?=^ {2}[\\w-]+:\\s*\\n|$(?![\\s\\S]))`, 'm')
  );
  expect(match, `${name} job`).not.toBeNull();
  return (match as RegExpMatchArray)[1];
}

describe('pr ci workflow', () => {
  test('keeps full coverage on pull requests', () => {
    const workflowPath = resolvePath('../../../../.github/workflows/ci.yml');
    const trustedAuthorGate =
      'contains(fromJSON(\'["COLLABORATOR","MEMBER","OWNER"]\'), github.event.pull_request.author_association)';

    expect(fs.existsSync(workflowPath)).toBe(true);

    const workflow = fs.readFileSync(workflowPath, 'utf8');

    expect(workflow).toContain('name: CI');
    expect(workflow).toContain('pull_request:');
    // Unrestricted target branches keep validation available when the product
    // default branch changes, including the current feat/activate-in-place.
    expect(workflow).not.toMatch(/^\s+branches:/m);
    // Every source-executing job is gated: validate (matrix), build, test and rust-tests.
    expect(workflow.split(trustedAuthorGate).length - 1).toBe(4);
    expect(workflow).toContain('needs: [validate, build, test, rust-tests]');
    expect(workflow).toContain('for result in "$VALIDATE" "$BUILD" "$TEST" "$RUST_TESTS"; do');
    // The whole Rust workspace is tested, from the lockfile.
    expect(workflow).toContain('run: cargo test --workspace --locked');
    expect(workflow).toContain('group: ci-${{ github.ref }}');
    expect(workflow).toContain('cancel-in-progress: true');
    expect(workflow).toContain('fail-fast: false');
    expect(workflow).toContain('runs-on: ubuntu-latest');
    expect(workflow).not.toContain('self-hosted');
    // No TypeScript production source remains, so no typecheck, lint or format step.
    expect(workflow).not.toContain('bun run typecheck');
    expect(workflow).not.toContain('bun run lint');
    expect(workflow).not.toContain('bun run format:check');
    expect(workflow).toContain("cmd: 'cargo run --locked -p aac-xtask -- check personal'");
    expect(workflow).toContain("cmd: 'cargo run --locked -p aac-xtask -- check inventory'");
    // Every job installs straight from the lockfile: there is no dependency wrapper script.
    expect(workflow).not.toContain('scripts/ensure-deps.sh');
    expect(workflow.split('run: bun install --frozen-lockfile').length - 1).toBe(4);
    expect(workflow).toContain(
      "key: ${{ runner.os }}-bun-cache-v3-${{ hashFiles('bun.lock', 'web-dashboard/Cargo.lock') }}"
    );
    expect(workflow).not.toContain('ui/bun.lock');
    expect(workflow).not.toContain('restore-keys:');
    expect(workflow).toContain('name: dist');
    expect(workflow).toContain('path: dist/');
    expect(workflow).toContain('needs: [build]');
    expect(workflow).toContain('run: bun run test:all');
    // The retained Qwen bridge collector and its fixture are deleted, so no job runs Python.
    expect(workflow).not.toContain('name: Test offline Qwen plan collector');
    expect(workflow).not.toContain('plan_usage_test.py');
    expect(workflow).not.toContain('CCS_E2E_SKIP_BUILD');
    expect(workflow).not.toContain('test:e2e');
  });

  test('ships the Linux history store and status readers once, before the dist upload', () => {
    const workflow = fs.readFileSync(resolvePath('../../../../.github/workflows/ci.yml'), 'utf8');
    // Cut to the job: three `indexOf` calls over the whole file prove textual order anywhere, so a step
    // moved to another job that happens to sit between them would still read as ordered.
    const buildJob = jobBlock(workflow, 'build');
    const build = buildJob.indexOf('run: bun run build:all');
    const natives = buildJob.indexOf('bun run store:build\n          bun run status:build');
    const upload = buildJob.indexOf('name: Upload dist artifact');
    // tests/spec/read-http-parity.ts refuses a stub store; the modules must be in dist/ before upload.
    expect(build).toBeGreaterThan(-1);
    expect(natives).toBeGreaterThan(build);
    expect(upload).toBeGreaterThan(natives);
    // Once, and in that job: a second copy elsewhere would leave the artifact to a job nobody ordered.
    expect(workflow.match(/bun run store:build/g)?.length).toBe(1);
    expect(buildJob.match(/bun run store:build/g)?.length).toBe(1);
  });

  test('keeps the in-checkout Bun cache out of every git-listed scan', () => {
    const workflow = fs.readFileSync(resolvePath('../../../../.github/workflows/ci.yml'), 'utf8');
    const ignore = fs.readFileSync(resolvePath('../../../../.gitignore'), 'utf8');
    expect(workflow).toContain('BUN_INSTALL_CACHE_DIR: ${{ github.workspace }}/.bun/install/cache');
    expect(ignore).toMatch(/^\.bun\/$/m);
  });
});
