import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { installWasmSeam } from './wasm-seam-stub.mjs';

const controller = readFileSync(new URL('../../web-dashboard/leptos/src/accounts/controller/mod.rs', import.meta.url), 'utf8');
const constList = (anchor) => {
  const from = controller.indexOf(anchor) + anchor.length;
  return [...controller.slice(from, controller.indexOf('];', from)).matchAll(/"([a-z0-9-]+)"/g)].map((m) => m[1]);
};
const MUTATING_ACTIONS = constList('pub const MUTATING_ACTIONS: &[&str] = &[');
const HANDLED_ACTIONS = constList('pub const HANDLED_ACTIONS: &[&str] = &[');

installWasmSeam();
const PAGE_ACTIONS = new Set(JSON.parse(globalThis.aacWasm.exports.pageActionsJson()));

test('the allowlist covers every Accounts & Settings change and never sign-in, the frame\'s commands or the canvas', () => {
  for (const kind of MUTATING_ACTIONS) assert.ok(PAGE_ACTIONS.has(kind), `${kind} is a page action`);
  for (const kind of ['details', 'details-closed', 'launch', 'account-rename',
    'flow-submit', 'flow-copy', 'flow-open-url', 'refuse', 'line-cancel', 'pw-toggle', 'pw-typing', 'refresh-interval', 'update-cancel', 'update-retry',
    'install-app']) {
    assert.ok(PAGE_ACTIONS.has(kind), `${kind} is a page action`);
  }
  for (const kind of ['login', 'setup', 'setup-typing', 'login-overlay', 'login-field-focus', 'login-limit-over', 'probe-rect',
    'content-rect', 'content-cover', 'overlay-open', 'overlay-close', 'navigate', 'navigate-dashboard', 'navigate-analytics',
    'theme', 'refresh', 'update-apps', 'logout', 'auth-recheck', 'analytics-refresh', 'analytics-activity-interval',
    'analytics-metric-key', 'analytics-account', 'analytics-account-id', 'analytics-metric',
    'activate', 'antigravity-activate', 'activation-confirm', 'activation-cancel', 'automatic', 'threshold',
    'antigravity-automatic', 'antigravity-threshold', 'antigravity-pool', 'antigravity-cooldown']) {
    assert.equal(PAGE_ACTIONS.has(kind), false, `${kind} is not a page action`);
  }
});

test('the Analytics page controls are page actions; its refresh is the frame\'s own Refresh', () => {
  for (const kind of ['analytics-range', 'analytics-custom', 'analytics-provider', 'analytics-split', 'analytics-cache', 'analytics-donut',
    'analytics-cbm-sort', 'analytics-donut-open', 'analytics-heat', 'analytics-focus', 'analytics-compare', 'analytics-group', 'analytics-layout']) {
    assert.ok(PAGE_ACTIONS.has(kind), kind);
  }
  assert.equal(PAGE_ACTIONS.has('analytics-refresh'), false);
});

test('every action the Accounts controller handles is a page action, so no row control is dropped', () => {
  assert.ok(HANDLED_ACTIONS.length > 40, `found ${HANDLED_ACTIONS.length} handled kinds`);
  for (const kind of HANDLED_ACTIONS) assert.ok(PAGE_ACTIONS.has(kind), `${kind} is a page action`);
  assert.ok(PAGE_ACTIONS.has('remove-wallet'));
});
