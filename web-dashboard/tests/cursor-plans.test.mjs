// The page tables live in the wasm runtime; install the seam from their canonical files before any call.
import { installWasmSeam } from './wasm-seam-stub.mjs';

installWasmSeam();

import test from 'node:test';
import assert from 'node:assert/strict';
import { dashboardViewModel, detailsViewModel, planLabel } from '../public/view-model.mjs';
import { accountsViewModel } from '../public/accounts-view.mjs';
import { dashboardView } from '../public/accounts-data.mjs';

const now = Date.parse('2026-10-14T12:00:00Z');
const H = 3_600_000;
const iso = (value) => new Date(value).toISOString();
const pool = (key = 'grok-shared-weekly', extra = {}) => ({
  key,
  label: 'Grok and Composer',
  kind: 'rate_limit',
  windowMinutes: 10080,
  usedPercent: 25,
  remainingPercent: 75,
  used: null,
  limit: null,
  remaining: null,
  resetAt: iso(now + 48 * H),
  ...extra,
});
const account = (plan = 'premium', windows = [pool()], extra = {}) => ({
  id: 'cursor:one',
  provider: 'cursor',
  providerLabel: 'Cursor',
  email: 'one@example.test',
  plan,
  status: 'ok',
  source: 'Cursor desktop',
  sampledAt: iso(now),
  platform: 'windows',
  windows,
  ...extra,
});
const data = (accounts) => ({ accounts, settings: {}, updatedAt: iso(now) });
const point = (t, usedPercent) => ({
  sampledAt: iso(t),
  usedPercent,
  resetAt: iso(now + 48 * H),
  status: 'ok',
});

test('Cursor plan codes identify X subscriptions and legacy tiers across all account views', () => {
  for (const [code, label] of [
    ['plus', 'X Plus'],
    ['premium', 'X Premium'],
    ['super', 'X Super'],
    ['unified_ultra', 'X Ultra'],
    ['free', 'Free'],
    ['pro', 'Pro'],
    ['pro_plus', 'Pro+'],
    ['ultra', 'Cursor Ultra'],
    ['team', 'Team'],
    ['enterprise', 'Enterprise'],
  ]) {
    const a = account(code);
    const dashboard = data([a]);
    assert.equal(planLabel(code, 'cursor'), label);
    assert.equal(dashboardViewModel(dashboard, { now }).cards[0].plan, label);
    assert.equal(detailsViewModel(dashboard, a.id, { now }).subLead, `Cursor · ${label}`);
    const management = accountsViewModel(dashboard, { now });
    assert.equal(
      [...management.colA, ...management.colB].find((p) => p.id === 'cursor').rows[0].meta,
      label
    );
    assert.equal(dashboardView(dashboard).providers.find((p) => p.id === 'cursor').plan, label);
    // the Analytics page's own rows are the served view's (aac-views, pinned to the recorded cases)
  }
  assert.equal(planLabel('plus', 'codex'), 'Plus', 'other provider labels stay unchanged');
  assert.equal(
    planLabel('unified_ultra'),
    'unified_ultra',
    'a plan string alone does not select Cursor semantics'
  );
  assert.equal(
    planLabel('future-plan', 'cursor'),
    'future-plan',
    'unknown plans retain their reported name'
  );
});
