import { existsSync, readFileSync } from 'node:fs';
import { describe, expect, it } from 'bun:test';

const retiredHelpers = [
  'scripts/account-usage/claude_usage.py',
  'scripts/account-usage/cursor_usage.py',
  'scripts/account-usage/desktop_helpers.py',
  'scripts/account-usage/desktop_usage.py',
  'scripts/account-usage/failover_additional.py',
  'scripts/account-usage/failover_core.py',
  'scripts/account-usage/failover_special.py',
  'scripts/account-usage/failover_usage.py',
  'scripts/account-usage/key_store.py',
  'scripts/account-usage/muse_console.py',
  'scripts/account-usage/muse_native.py',
  'scripts/account-usage/plan_common.py',
  'scripts/account-usage/plan_usage.py',
  'scripts/account-usage/signin_expiry.py',
  'scripts/antigravity',
  'scripts/claude-history',
  'scripts/claude-signin',
  'scripts/analytics-remote',
  'scripts/app-updates',
  'crates/aac-http/src/app_updates/helpers.rs',
  'crates/aac-http/src/app_updates/helper_sync.py',
  'crates/aac-http/src/app_updates/helper_rollback.py',
  'crates/aac-http/src/claude_host/mac.py',
  'crates/aac-http/src/claude_host/windows.ps1',
];

describe('the shipped runtime has no retired Python helper surface', () => {
  it('does not package or execute the replaced helper trees', () => {
    expect(retiredHelpers.filter((path) => existsSync(path))).toEqual([]);
    // The browser-bridge collector tree went with the bridges: the Rust agent reads the
    // same providers natively, so no account-usage Python module is left to run.
    expect(existsSync('scripts/account-usage')).toBe(false);
    expect(existsSync('tests/unit/account-usage')).toBe(false);

    // The container runs the Rust dashboard alone: no Python runtime is installed there.
    const dockerfile = readFileSync('docker/Dockerfile', 'utf8');
    const runtime = dockerfile.slice(dockerfile.indexOf(' AS runtime'));
    expect(runtime).toContain(' AS runtime');
    expect(runtime).not.toMatch(/apt-get install[^\n]*python3/);

    // The share keeps the portable Python reader: every computer's agents run
    // `python3 <share>/aac-usage` (release 35), so it is a live reader, not a helper.
    const snapshotClient = readFileSync('crates/aac-snapshot/src/client.rs', 'utf8');
    expect(snapshotClient).toContain('scripts/agent-usage/aac-usage"');

    const collection = readFileSync('crates/aac-http/src/collection.rs', 'utf8');
    expect(collection).not.toContain('account_usage::helper');
    expect(collection).not.toContain('read_helper');


    const updates = readFileSync('crates/aac-http/src/app_updates/mod.rs', 'utf8');
    expect(updates).not.toContain('mod helpers');

    const snapshot = readFileSync('crates/aac-snapshot/src/client.rs', 'utf8');
    expect(snapshot).not.toContain('scripts/claude-signin');
    expect(snapshot).not.toContain('RUNNER_FILES');
  });
});
