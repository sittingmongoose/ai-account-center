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
    expect(workflow).toContain('crates/aac-xtask/src/test_run.rs');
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

  test('ships one dashboard build and no native modules', () => {
    const workflow = fs.readFileSync(
      resolvePath('../../../../.github/workflows/push-ci.yml'),
      'utf8'
    );
    const build = workflow.indexOf('run: bun run build:all');
    const upload = workflow.indexOf('name: Upload dist artifact');
    expect(build).toBeGreaterThan(-1);
    expect(upload).toBeGreaterThan(build);
    expect(workflow).not.toContain('bun run store:build');
    expect(workflow).not.toContain('bun run status:build');
    expect(workflow).not.toContain('*.node');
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
