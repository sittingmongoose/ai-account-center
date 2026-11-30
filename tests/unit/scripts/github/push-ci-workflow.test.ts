import { describe, expect, test } from 'bun:test';
import * as fs from 'node:fs';
import * as path from 'node:path';

function resolvePath(relativePath: string) {
  return path.resolve(import.meta.dir, relativePath);
}

describe('push ci workflow', () => {
  test('validates pushed branches without publishing a release', () => {
    const workflowPath = resolvePath('../../../../.github/workflows/push-ci.yml');

    expect(fs.existsSync(workflowPath)).toBe(true);

    const workflow = fs.readFileSync(workflowPath, 'utf8');

    expect(workflow).toContain('name: Push CI');
    expect(workflow).toContain('push:');
    expect(workflow).not.toMatch(/^\s+branches:/m);
    expect(workflow).toContain('group: push-ci-${{ github.ref }}');
    expect(workflow).toContain('cancel-in-progress: true');
    expect(workflow).toContain('runs-on: ubuntu-latest');
    expect(workflow).not.toContain('self-hosted');
    expect(workflow).toContain(
      "key: ${{ runner.os }}-bun-cache-v3-${{ hashFiles('bun.lock', 'web-dashboard/Cargo.lock') }}"
    );
    expect(workflow).not.toContain('ui/bun.lock');
    expect(workflow).not.toContain('restore-keys:');
    expect(workflow).toContain('name: ${{ matrix.check.name }}');
    // No TypeScript production source remains, so no typecheck, lint or format step.
    expect(workflow).not.toContain('bun run typecheck');
    expect(workflow).not.toContain('bun run lint');
    expect(workflow).not.toContain('bun run format:check');
    expect(workflow).toContain("cmd: 'cargo run --locked -p aac-xtask -- check personal'");
    expect(workflow).toContain("cmd: 'cargo run --locked -p aac-xtask -- check inventory'");
    // Every job installs straight from the lockfile: there is no dependency wrapper script.
    expect(workflow).not.toContain('scripts/ensure-deps.sh');
    expect(workflow.split('run: bun install --frozen-lockfile').length - 1).toBe(4);
    // The whole Rust workspace is tested on every push, from the lockfile.
    expect(workflow).toContain('name: rust-tests');
    expect(workflow).toContain('run: cargo test --workspace --locked');
    expect(workflow).toContain('run: bun run build:all');
    expect(workflow).toContain("FAST_TEST_BUDGET_SECONDS: '90'");
    expect(workflow).toContain('name: Test fast bucket with perf budget');
    expect(workflow).toContain('bun run test:fast');
    expect(workflow).toContain('test_status=$?');
    expect(workflow).toContain('exit "$test_status"');
    expect(workflow).toContain('::warning::test:fast took ${elapsed_seconds}s');
    expect(workflow).toContain('scripts/run-test-bucket.js');
    expect(workflow).toContain('run: bun run test:slow');
    // The retained Qwen bridge collector and its fixture are deleted, so no job runs Python.
    expect(workflow).not.toContain('name: Test offline Qwen plan collector');
    expect(workflow).not.toContain('plan_usage_test.py');
    expect(workflow).not.toContain('CCS_E2E_SKIP_BUILD');
    expect(workflow).not.toContain('test:e2e');
    expect(workflow).not.toMatch(
      /npm publish|semantic-release|gh release|docker\/build-push-action/
    );
  });

  test('fails the fast bucket past its ceiling and keeps the elapsed seconds', () => {
    const workflow = fs.readFileSync(
      resolvePath('../../../../.github/workflows/push-ci.yml'),
      'utf8'
    );

    // A warning alone kept a five-times-over-budget bucket green (TEST-AUDIT U-3).
    expect(workflow).toContain("FAST_TEST_CEILING_SECONDS: '180'");
    expect(workflow).toContain('budget_status=1');
    expect(workflow).toContain('exit "$budget_status"');
    expect(workflow).toContain('if (( test_status != 0 )); then exit "$test_status"; fi');
    // The step writes down what it measured, and the run keeps that file.
    expect(workflow).toContain('> fast-bucket.json');
    expect(workflow).toContain('name: fast-bucket-timing');
    expect(workflow).toContain('if-no-files-found: warn');
    // The ceiling sits above the budget, so the budget keeps warning instead of failing.
    const budget = Number(workflow.match(/FAST_TEST_BUDGET_SECONDS: '(\d+)'/)?.[1]);
    const ceiling = Number(workflow.match(/FAST_TEST_CEILING_SECONDS: '(\d+)'/)?.[1]);
    expect(ceiling).toBeGreaterThan(budget);
  });

  test('ships the Linux history store and status readers the spec suite needs', () => {
    const workflow = fs.readFileSync(
      resolvePath('../../../../.github/workflows/push-ci.yml'),
      'utf8'
    );
    const build = workflow.indexOf('run: bun run build:all');
    const natives = workflow.indexOf('bun run store:build\n          bun run status:build');
    const upload = workflow.indexOf('name: Upload dist artifact');
    // tests/spec/read-http-parity.ts refuses a stub store; the modules must be in dist/ before upload.
    expect(build).toBeGreaterThan(-1);
    expect(natives).toBeGreaterThan(build);
    expect(upload).toBeGreaterThan(natives);
  });

  test('keeps the in-checkout Bun cache out of every git-listed scan', () => {
    const workflow = fs.readFileSync(
      resolvePath('../../../../.github/workflows/push-ci.yml'),
      'utf8'
    );
    const ignore = fs.readFileSync(resolvePath('../../../../.gitignore'), 'utf8');
    // CI keeps BUN_INSTALL_CACHE_DIR inside the checkout; untracked scans (tests/spec/inventory.mjs
    // uses `git ls-files --others --exclude-standard`) must not see the cached packages' tests.
    expect(workflow).toContain('BUN_INSTALL_CACHE_DIR: ${{ github.workspace }}/.bun/install/cache');
    expect(ignore).toMatch(/^\.bun\/$/m);
  });
});
