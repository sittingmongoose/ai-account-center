// The page tables live in the wasm runtime; install the seam from their canonical files before any call.
import { installWasmSeam } from './wasm-seam-stub.mjs';

installWasmSeam();

import test from 'node:test';
import assert from 'node:assert/strict';
import {
  VIEW_MODEL_VERSION,
  dashboardViewModel,
  detailsViewModel,
  chromeView,
  updateViewModel,
  providerRegistry,
  meterView,
  amountView,
  intervalLabel,
  parseIntervalLabel,
  valueText,
  wordsOf,
  resetClock,
  shortWindowLabel,
  isMaxPlan,
  accountName,
  period,
} from '../public/view-model.mjs';
import { getDisplayTimeZone, setDisplayTimeZone, displayFormat } from '../public/time-format.mjs';

const now = Date.parse('2026-10-01T15:16:00Z');
const at = (minutes) => new Date(now + minutes * 60_000).toISOString();
const window = (overrides = {}) => ({
  key: 'seven_day',
  label: 'Weekly usage',
  kind: 'rate_limit',
  usedPercent: 10,
  remainingPercent: 90,
  resetAt: at(60 * 24),
  windowMinutes: 10080,
  used: null,
  limit: null,
  unit: null,
  ...overrides,
});
const account = (overrides = {}) => ({
  id: 'codex:one',
  provider: 'codex',
  providerLabel: 'Codex',
  label: 'Codex',
  email: 'one@example.test',
  plan: 'pro',
  platform: 'ubuntu',
  source: 'Native quota',
  status: 'ok',
  message: null,
  fetchedAt: at(-1),
  sampledAt: at(-1),
  isActive: false,
  windows: [window()],
  capabilities: { codexProfile: 'one', claudeProfileId: null, claudePlatforms: [] },
  ...overrides,
});
const claude = (id, plan, windows) =>
  account({
    id: `claude:${id}`,
    provider: 'claude',
    providerLabel: 'Claude',
    email: `${id}@example.test`,
    plan,
    platform: 'mac',
    capabilities: { codexProfile: null, claudeProfileId: id, claudePlatforms: ['mac', 'windows'] },
    windows,
  });
const data = (accounts, extra = {}) => ({
  schemaVersion: 1,
  updatedAt: at(0),
  settings: { refreshIntervalSeconds: 60 },
  accounts,
  ...extra,
});
const section = (vm, id) => vm.sections.find((row) => row.id === id);

test('the view model is versioned and lists Claude, Codex and Antigravity sections, then provider cards', () => {
  const vm = dashboardViewModel(
    data([
      account(),
      claude('a', 'max', [window()]),
      account({
        id: 'antigravity:a',
        provider: 'antigravity',
        email: 'ag@example.test',
        windows: [window({ key: 'gemini-weekly', label: 'Gemini Models · Weekly' })],
        capabilities: {},
      }),
      account({
        id: 'kimi-code:a',
        provider: 'kimi-code',
        email: 'k@example.test',
        windows: [window({ key: 'weekly', label: 'Weekly' })],
      }),
      account({
        id: 'cursor:a',
        provider: 'cursor',
        email: 'c@example.test',
        windows: [window({ key: 'plan-reported', label: 'Included usage', windowMinutes: null })],
      }),
    ]),
    { now }
  );
  assert.equal(vm.version, VIEW_MODEL_VERSION);
  assert.equal(vm.version, 3);
  assert.deepEqual(
    vm.sections.map((row) => row.id),
    ['claude', 'codex', 'antigravity']
  );
  assert.deepEqual(
    vm.cards.map((card) => card.id),
    ['cursor:a', 'kimi-code:a']
  );
  assert.deepEqual(
    vm.cards.map((card) => card.provider),
    ['cursor', 'kimi-code']
  );
  assert.deepEqual(
    vm.registry.map((row) => row.id),
    ['claude', 'codex', 'antigravity', 'cursor', 'muse', 'kimi-code', 'qwen', 'zai', 'opencode-go', 'mistral']
  );
  assert.equal(vm.registry.find((row) => row.id === 'muse').count, 0);
  // no Antigravity section without Antigravity accounts
  assert.equal(section(dashboardViewModel(data([account()]), { now }), 'antigravity'), undefined);
});

test('hidden providers sent by the backend leave the dashboard and are marked in the registry', () => {
  const accounts = [
    account(),
    account({ id: 'kimi-code:a', provider: 'kimi-code', windows: [window({ key: 'weekly' })] }),
  ];
  const vm = dashboardViewModel(
    data(accounts, {
      settings: {
        refreshIntervalSeconds: 60,
        hiddenProviders: ['kimi-code', 'codex', 'not-a-provider'],
      },
    }),
    { now }
  );
  assert.equal(vm.cards.length, 0);
  assert.equal(section(vm, 'codex'), undefined);
  assert.equal(vm.registry.find((row) => row.id === 'kimi-code').visible, false);
  assert.equal(vm.registry.find((row) => row.id === 'cursor').visible, true);
  assert.deepEqual(
    providerRegistry(data(accounts)).filter((row) => !row.visible),
    []
  );
});

test('Claude shows a Fable meter only for Max plans: real when reported, "Not reported yet" when absent, never zero', () => {
  const fable = window({
    key: 'seven_day_fable',
    label: 'Weekly Fable usage',
    usedPercent: 0,
    remainingPercent: 100,
  });
  const vm = dashboardViewModel(
    data([
      claude('max-reported', 'max', [
        window({ key: 'five_hour', label: 'Five-hour usage', windowMinutes: 300 }),
        window(),
        fable,
      ]),
      claude('max-missing', 'max_20x', [window()]),
      claude('pro', 'pro', [window(), { ...fable }]),
    ]),
    { now }
  );
  const claudeSection = section(vm, 'claude');
  assert.deepEqual(
    claudeSection.columns.map((c) => c.label),
    ['5-hour', 'Weekly', 'Fable']
  );
  const [reported, missing, pro] = claudeSection.rows;
  assert.equal(reported.cells[2].hasValue, true);
  assert.equal(reported.cells[2].valueText, '0');
  assert.equal(reported.cells[2].key, 'claude:max-reported|seven_day_fable');
  assert.equal(missing.cells[2].hasValue, false);
  assert.equal(missing.cells[2].naText, 'Not reported yet');
  assert.equal(missing.cells[2].valueText, '');
  // Pro: no Fable cell on Home even when a Fable window exists (it may appear in Details)
  assert.equal(pro.cells[2].key, '');
  assert.equal(pro.cells[2].hasValue, false);
  assert.equal(pro.cells[2].naText, '');
  // a missing 5-hour reading beside a shown column is an empty cell, not a missing-data meter
  assert.equal(missing.cells[0].key, '');
  assert.equal(missing.cells[0].hasValue, false);
  assert.equal(missing.cells[0].naText, '');
  // no Max account: no Fable column at all; no five_hour window: no 5-hour column either
  assert.deepEqual(
    section(
      dashboardViewModel(data([claude('pro', 'pro', [window()])]), { now }),
      'claude'
    ).columns.map((c) => c.key),
    ['weekly']
  );
});

test('a surface-scoped Fable window never replaces the global Fable quota, in either order', () => {
  const surface = window({
    key: 'seven_day_fable_code',
    label: 'Weekly Fable (Code) usage',
    usedPercent: 90,
    remainingPercent: 10,
  });
  const global = window({
    key: 'seven_day_fable',
    label: 'Weekly Fable usage',
    usedPercent: 10,
    remainingPercent: 90,
  });
  const fiveHour = window({ key: 'five_hour', label: 'Five-hour usage', windowMinutes: 300 });
  for (const ordered of [
    [fiveHour, window(), surface, global],
    [fiveHour, window(), global, surface],
  ]) {
    const fableSection = section(dashboardViewModel(data([claude('max', 'max', ordered)]), { now }), 'claude');
    assert.deepEqual(
      fableSection.columns.map((c) => c.label),
      ['5-hour', 'Weekly', 'Fable (Code)', 'Fable']
    );
    const row = fableSection.rows[0];
    assert.equal(row.cells[2].valueText, '90');
    assert.equal(row.cells[2].key, 'claude:max|seven_day_fable_code');
    assert.equal(row.cells[3].valueText, '10');
    assert.equal(row.cells[3].key, 'claude:max|seven_day_fable');
  }
  // surface window alone on a Max account: the global Fable cell stays unreported
  const onlySurface = section(
    dashboardViewModel(data([claude('surface-only', 'max', [window(), surface])]), { now }),
    'claude'
  );
  assert.deepEqual(
    onlySurface.columns.map((c) => c.label),
    ['Weekly', 'Fable (Code)', 'Fable']
  );
  const onlyRow = onlySurface.rows[0];
  assert.equal(onlyRow.cells[1].valueText, '90');
  assert.equal(onlyRow.cells[2].hasValue, false);
  assert.equal(onlyRow.cells[2].naText, 'Not reported yet');
});

test('Codex: no 5-hour column unless one is reported, Chat pass stays hidden, the live login carries no mark', () => {
  const chat = window({ key: 'extra_additional_1', label: 'Chat pass · weekly', usedPercent: 50 });
  const active = account({
    id: 'codex:a',
    email: 'a@example.test',
    isActive: true,
    windows: [window({ usedPercent: 92.125, remainingPercent: 7.875 }), chat],
    capabilities: { codexProfile: 'a' },
  });
  const other = account({
    id: 'codex:b',
    email: 'b@example.test',
    windows: [
      window({ usedPercent: 9 }),
      window({
        key: 'extra_additional_2',
        label: 'Additional rate limit',
        windowMinutes: 300,
        usedPercent: 99,
      }),
    ],
    capabilities: { codexProfile: 'b' },
  });
  let codex = section(dashboardViewModel(data([active, other]), { now }), 'codex');
  assert.deepEqual(
    codex.columns.map((c) => c.key),
    ['weekly']
  );
  assert.equal(codex.kind, 'accounts');
  assert.equal(JSON.stringify(codex).includes('Chat pass'), false);
  assert.equal(codex.rows[0].cells[0].valueText, '92.13');
  assert.equal('activeId' in codex, false);
  assert.equal('active' in codex.rows[0], false);
  assert.equal('activeLabel' in codex.rows[0], false);
  assert.equal('active' in codex.rows[1], false);
  assert.equal(codex.rows[1].profile, 'b');
  assert.equal(codex.meta, '2 accounts');
  // Account switching was removed: no switch controls, point or auto-switch view.
  for (const key of ['switchable', 'canSwitch', 'auto']) assert.equal(key in codex, false, key);
  for (const key of ['canActivate', 'activateKind', 'activateHint', 'confirm', 'confirmRuns'])
    assert.equal(key in codex.rows[1], false, key);
  assert.equal('notch' in codex.rows[0].cells[0], false);
  // one account reports the canonical five-hour window: the column appears, the other row gets an empty cell
  const plus = account({
    id: 'codex:c',
    email: 'c@example.test',
    windows: [
      window({
        key: 'five_hour',
        label: '5h',
        windowMinutes: 300,
        usedPercent: 0,
        remainingPercent: 100,
      }),
      window(),
    ],
    capabilities: { codexProfile: 'c' },
  });
  codex = section(dashboardViewModel(data([active, plus]), { now }), 'codex');
  assert.deepEqual(
    codex.columns.map((c) => c.key),
    ['five', 'weekly']
  );
  assert.equal(codex.rows[0].cells[0].key, '');
  assert.equal(codex.rows[1].cells[0].hasValue, true);
  assert.equal(codex.rows[1].cells[0].valueText, '0');
});

test('Antigravity is the same kind of section, with no live-login mark', () => {
  const windows = [
    window({ key: 'cli-gemini-weekly', label: 'Gemini Models · Weekly', usedPercent: 0.0886 }),
    window({
      key: 'cli-gemini-5h',
      label: 'Gemini Models · 5-hour',
      windowMinutes: 300,
      usedPercent: 0,
    }),
    window({ key: 'cli-3p-weekly', label: 'Claude and GPT models · Weekly' }),
    window({ key: 'cli-3p-5h', label: 'Claude and GPT models · 5-hour', windowMinutes: 300 }),
  ];
  const ag = section(
    dashboardViewModel(
      data([
        account({
          id: 'antigravity:a',
          provider: 'antigravity',
          email: 'ag@example.test',
          plan: 'Google AI Pro',
          windows,
          capabilities: {},
        }),
      ]),
      { now }
    ),
    'antigravity'
  );
  assert.equal(ag.kind, 'accounts');
  assert.deepEqual(
    ag.columns.map((c) => c.label),
    ['Gemini 5-hour, in T3 (Antigravity CLI)', 'Gemini weekly, in T3 (Antigravity CLI)', 'Claude and GPT 5-hour, in T3 (Antigravity CLI)', 'Claude and GPT weekly, in T3 (Antigravity CLI)']
  );
  assert.equal(ag.rows[0].cells[1].valueText, '0.09');
  assert.equal('active' in ag.rows[0], false);
  assert.equal('activeId' in ag, false);
  assert.equal('canActivate' in ag.rows[0], false);
  assert.equal('auto' in ag, false);
});

test('meters keep raw overage and at most two decimals; packs, balances and spend are amounts, never meters', () => {
  const over = meterView(
    account(),
    window({ usedPercent: 129.567, used: 648, limit: 500, unit: 'requests' }),
    { now }
  );
  assert.equal(over.value, 129.567);
  assert.equal(over.valueText, '129.57');
  assert.equal(over.overText, '29.57');
  assert.equal(over.amount, '648 of 500 requests');
  const missing = meterView(account(), window({ usedPercent: null, remainingPercent: null }), {
    now,
  });
  assert.equal(missing.hasValue, false);
  assert.equal(missing.valueText, '');
  assert.equal(missing.reset, '');
  assert.equal(missing.naText, 'Unavailable');
  const noReset = meterView(account(), window({ resetAt: null }), { now });
  assert.equal(noReset.reset, 'no reset reported');
  assert.equal(noReset.resetExact, '');
  assert.equal(meterView(account(), window({ resetAt: at(90) }), { now }).resetSoon, true);
  assert.equal(
    meterView(account(), window({ resetAt: at(90) }), { now }).reset,
    'resets in 1h 30m'
  );
  assert.equal(valueText(0.0886), '0.09');
  const qwen = account({
    id: 'qwen:a',
    provider: 'qwen',
    windows: [
      window({
        key: 'monthly',
        label: 'Monthly',
        usedPercent: 25.061,
        windowMinutes: null,
        used: 45109.83,
        limit: 180000,
        unit: 'credits',
      }),
      window({
        key: 'subscription',
        label: 'Plan subscription',
        usedPercent: null,
        remainingPercent: null,
        expiresAt: at(60 * 24 * 19),
      }),
      window({
        key: 'addon-pack-1',
        label: 'Additional credit pack 1',
        kind: 'balance',
        usedPercent: 100,
        remaining: 0,
        limit: 20000,
        unit: 'credits',
        expiresAt: at(60 * 24 * 7),
      }),
    ],
  });
  const card = dashboardViewModel(data([qwen]), { now }).cards[0];
  assert.deepEqual(
    card.meters.map((m) => m.label),
    ['Monthly']
  );
  assert.equal(card.amounts.length, 1);
  assert.equal(card.amounts[0].label, 'Credit pack 1');
  assert.equal(card.amounts[0].value, '0');
  assert.equal(card.amounts[0].spent, true);
  // The subscription is never a row of its own: its end date is the card's one-line note (the concept's
  // "Plan subscription ends ..."), taken from the expiry the monthly window carries.
  assert.equal(
    [...card.meters, ...card.amounts].some((row) => /subscription/i.test(row.label)),
    false
  );
  assert.match(card.planNote, /^Plan subscription ends /);
  assert.equal(
    amountView(account(), {
      key: 'credits_balance',
      label: 'Extra usage credits',
      kind: 'balance',
      remaining: 62500,
      unit: 'credits',
    }).value,
    '62,500 credits'
  );
  assert.equal(
    amountView(account(), {
      key: 'extra_usage',
      label: 'Extra usage',
      kind: 'extra_usage',
      enabled: false,
      limit: 50,
      unit: 'USD',
    }).value,
    'Off'
  );
  const zai = account({
    id: 'zai:a',
    provider: 'zai',
    windows: [
      window({ key: 'usage-2', label: 'Weekly · Tokens' }),
      {
        key: 'reset-packs-5h',
        label: 'Available 5-hour reset packs',
        kind: 'balance',
        unit: 'packs',
        remaining: 0,
      },
    ],
  });
  assert.equal(dashboardViewModel(data([zai]), { now }).cards[0].amounts.length, 0);
  // The collector rolls every reset pack of a kind into one row: left of total, used, soonest expiry.
  const expiry = new Date(now + 17 * 24 * 3600 * 1000).toISOString();
  const packs = (key, label, remaining, used, expiresAt) => ({
    key,
    label,
    kind: 'balance',
    unit: 'packs',
    remaining,
    used,
    limit: remaining + used,
    ...(expiresAt ? { expiresAt } : {}),
  });
  const rolled = dashboardViewModel(
    data([
      account({
        id: 'zai:a',
        provider: 'zai',
        windows: [
          window({ key: 'usage-2', label: 'Weekly · Tokens' }),
          packs('reset-packs-5h', '5-hour reset packs', 3, 2, expiry),
          packs('reset-packs-weekly', 'Weekly reset packs', 0, 5, null),
        ],
      }),
    ]),
    { now }
  ).cards[0];
  assert.deepEqual(
    rolled.amounts.map((a) => [a.label, a.value, a.unit]),
    [
      ['5-hour reset packs', '3', 'of 5 packs left'],
      ['Weekly reset packs', '0', 'of 5 packs left'],
    ]
  );
  assert.match(rolled.amounts[0].sub, /^2 used · Next expires /);
  assert.equal(rolled.amounts[1].sub, '5 used');
  // Two roll-ups are not "All 2 packs".
  assert.equal(rolled.packsNote, '');
});

test('a percentage-only extra usage keeps its percentage and its own expiration, never a reset', () => {
  // The case the deleted accounts-data fixture covered (main web-dashboard/tests/data.test.mjs:48): a reading that
  // reports utilization only, with an expiration and no reset. It stays visible as the percentage it reported, and
  // the expiration is not printed as (or mistaken for) a reset.
  const percentOnly = {
    key: 'extra_usage',
    label: 'Extra usage',
    kind: 'extra_usage',
    usedPercent: 112.25,
    remainingPercent: 0,
    resetAt: null,
    expiresAt: at(60 * 24 * 19),
    windowMinutes: null,
    used: null,
    limit: null,
    remaining: null,
    unit: null,
    enabled: true,
  };
  const view = amountView(account(), percentOnly, now);
  assert.equal(view.label, 'Extra usage');
  assert.equal(view.value, '112.25% used');
  assert.equal(view.unit, '');
  assert.match(view.sub, /^Expires Oct 20, /);
  assert.doesNotMatch(view.sub, /Resets/);
  // An already-passed expiration says so, and still no reset appears.
  const passed = amountView(account(), { ...percentOnly, expiresAt: at(-60) }, now);
  assert.match(passed.sub, /^Reported expiry passed /);
  assert.doesNotMatch(passed.sub, /Resets/);
  // Unlimited and switched-off readings report no percentage; a reading with an amount still shows the amount.
  assert.equal(amountView(account(), { ...percentOnly, unlimited: true }, now).value, 'Unavailable');
  assert.equal(
    amountView(account(), { ...percentOnly, enabled: false, limit: 50, unit: 'USD' }, now).value,
    'Off'
  );
  const amount = amountView(account(), { ...percentOnly, used: 32, limit: 500, unit: 'requests' }, now);
  assert.equal(amount.value, '32 requests');
  assert.equal(amount.unit, 'used');
  assert.equal(amount.sub, 'of 500 requests');
});

test('codex rows summarise credits and banked resets of that account only', () => {
  const row = section(
    dashboardViewModel(
      data([
        account({
          windows: [
            window(),
            {
              key: 'credits_balance',
              label: 'Extra usage credits',
              kind: 'balance',
              unit: 'credits',
              remaining: 62500,
              enabled: true,
            },
            {
              key: 'banked_resets_0',
              label: 'Banked resets',
              kind: 'balance',
              unit: 'resets',
              remaining: 1,
            },
          ],
        }),
      ]),
      { now }
    ),
    'codex'
  ).rows[0];
  assert.equal(row.amountsLine, '62.5K credits · 1 banked');
});

test('a long Codex amounts line also arrives as words so phone rows can wrap it', () => {
  const row = section(
    dashboardViewModel(
      data([
        account({
          isActive: true,
          windows: [
            window(),
            { key: 'credits_balance', kind: 'balance', unit: 'credits', enabled: false, status: 'cached', sampledAt: at(-1) },
            { key: 'banked_resets_0', kind: 'balance', unit: 'resets', remaining: 2, status: 'cached', sampledAt: at(-1) },
          ],
        }),
      ]),
      { now }
    ),
    'codex'
  ).rows[0];
  assert.equal(row.amountsLine, 'Credits off · 2 banked · cached, sampled 1m ago');
  // every word of the one-line runs, in order, with its weight: nothing dropped, nothing invented
  assert.deepEqual(
    row.amountsWords.map((w) => w.text).join(' '),
    row.amountsLine.split(/\s+/).join(' ')
  );
  assert.ok(row.amountsWords.every((w) => !/\s/.test(w.text)));
  assert.deepEqual(row.amountsWords.filter((w) => w.strong).map((w) => w.text), ['2']);
  const claude = section(dashboardViewModel(data([account({ provider: 'claude', id: 'claude:one' })]), { now }), 'claude');
  assert.deepEqual(claude.rows[0].amountsWords, []);
});

test('Codex banked totals include every expiration group and stay bound to each account', () => {
  const banked = (key, remaining, expiresAt = null) => ({
    key,
    label: 'Banked resets',
    kind: 'balance',
    unit: 'resets',
    remaining,
    expiresAt,
  });
  const two = account({
    windows: [
      window(),
      banked('banked_resets_0', 1, at(60 * 24 * 2)),
      banked('banked_resets_1', 1, at(60 * 24 * 5)),
    ],
  });
  const zero = account({ id: 'codex:two', windows: [banked('banked_resets', 0)] });
  const one = account({ id: 'codex:three', windows: [banked('banked_resets_0', 1)] });
  const rows = section(dashboardViewModel(data([two, zero, one]), { now }), 'codex').rows;
  assert.deepEqual(
    rows.map((row) => row.amountsLine),
    ['2 banked', '0 banked', '1 banked']
  );
  assert.equal(
    section(
      dashboardViewModel(data([{ ...two, windows: [...two.windows].reverse() }]), { now }),
      'codex'
    ).rows[0].amountsLine,
    '2 banked'
  );
  const details = detailsViewModel(data([two]), two.id, { now });
  assert.equal(details.amounts.filter((item) => /Banked resets/.test(item.label)).length, 2);
});

test('Codex banked totals do not report a partial count when a group is unknown', () => {
  const row = section(
    dashboardViewModel(
      data([
        account({
          windows: [
            { key: 'banked_resets_0', kind: 'balance', unit: 'resets', remaining: 1 },
            { key: 'banked_resets_1', kind: 'balance', unit: 'resets', remaining: null },
          ],
        }),
      ]),
      { now }
    ),
    'codex'
  ).rows[0];
  assert.equal(row.amountsLine, '');
});

test('the header status line is derived from the data and never claims live for cached readings', () => {
  assert.deepEqual(
    chromeView(data([account({ status: 'cached' })]), { now, intervalSeconds: 60 }).statusMore,
    'cached readings'
  );
  const live = chromeView(data([account()]), { now: Date.parse(at(0)) + 3_000 });
  assert.equal(live.statusLead, 'Updated');
  assert.equal(live.statusStrong, 'just now');
  assert.equal(live.statusMore, 'live');
  assert.equal(
    chromeView(data([account()]), { now: Date.parse(at(0)) + 125_000 }).statusStrong,
    '2m ago'
  );
  assert.equal(chromeView(data([account()]), { now, refreshing: true }).refreshing, true);
  assert.equal(chromeView(null, { now }).statusLead, 'Account data unavailable');
});

test('Details list every visible window, the amounts and the provenance of one account', () => {
  const d = data([
    claude('m', 'max', [
      window({ key: 'five_hour', label: 'Five-hour usage', windowMinutes: 300 }),
      window(),
      {
        key: 'prepaid_balance',
        label: 'Prepaid balance',
        kind: 'balance',
        unit: 'USD',
        remaining: 0,
      },
    ]),
  ]);
  const details = detailsViewModel(d, 'claude:m', { now });
  // the fixture names it "Codex": the name is the title and the email a fact of its own
  assert.equal(details.title, 'Codex');
  assert.deepEqual(details.facts[0], { label: 'Email', value: 'm@example.test', mono: false });
  assert.deepEqual(
    details.meters.map((m) => m.label),
    ['5-hour usage', 'Weekly usage']
  );
  assert.equal(details.amounts[0].value, '$0.00');
  assert.match(details.note, /Fable usage is not reported yet/);
  assert.deepEqual(
    details.facts.map((f) => f.label),
    ['Email', 'Status', 'Sampled', 'Fetched', 'Source', 'Platform', 'Profile']
  );
  assert.equal(detailsViewModel(d, 'nope', { now }), null);
});

test('refresh interval labels round-trip and Update apps reflects the job truthfully', () => {
  for (const seconds of [30, 60, 90, 120, 300, 3600])
    assert.equal(parseIntervalLabel(intervalLabel(seconds)), seconds);
  assert.equal(intervalLabel(90), '1 min 30 s');
  assert.equal(parseIntervalLabel('soon'), null);
  assert.deepEqual(
    updateViewModel({
      state: 'running',
      activePlatform: 'mac',
      results: [{ status: 'updated' }, { status: 'current' }],
    }),
    {
      running: true,
      done: false,
      count: 2,
      // no expectedResults: 12 apps on each of the 7 computers
      total: 84,
      tip: 'Updating apps on Mac · running apps may restart',
      summary: '2 results',
    }
  );
  // the job's own expectedResults wins
  assert.equal(updateViewModel({ state: 'running', expectedResults: 32, results: [] }).total, 32);
  assert.equal(updateViewModel({ state: 'completed', expectedResults: 24, results: [] }).total, 24);
  assert.equal(updateViewModel(null).total, 84);
  assert.equal(
    updateViewModel({
      state: 'running',
      activePlatform: 'ubuntu',
      hosts: {
        ubuntu: { state: 'running', currentApp: 'codex-cli', phase: 'updating' },
        mac: { state: 'running', currentApp: null, phase: 'checking' },
        windows: { state: 'running', currentApp: 'omp', phase: 'checking' },
        nas1: { state: 'running', currentApp: 'claude-code', phase: 'checking' },
      },
      results: [],
    }).tip,
    'Updating apps on Ubuntu, Mac, Windows and Nas1 · running apps may restart'
  );
  assert.equal(
    updateViewModel({
      state: 'running',
      hosts: {
        ubuntu: { state: 'done' },
        mac: { state: 'done' },
        windows: { state: 'done' },
        nas1: { state: 'running', currentApp: 'omp', phase: 'checking' },
      },
      results: [],
    }).tip,
    'Updating apps on Nas1 · running apps may restart'
  );
  assert.equal(
    updateViewModel(null).tip,
    'Update the Claude and Codex apps and CLIs on Ubuntu, Mac, Windows, Nas1, Alexis PC, Odroid and 1070ti'
  );
  assert.equal(
    updateViewModel({
      state: 'running',
      activePlatform: 'windows',
      hosts: {
        ubuntu: { state: 'done', currentApp: null, phase: null },
        mac: { state: 'done', currentApp: null, phase: null },
        windows: { state: 'running', currentApp: null, phase: 'checking' },
      },
      results: [],
    }).tip,
    'Updating apps on Windows · running apps may restart'
  );
  assert.equal(
    updateViewModel({ state: 'completed', results: [{ status: 'failed' }] }, { done: true }).done,
    true
  );
  assert.equal(updateViewModel(null).count, 0);
  assert.deepEqual(
    updateViewModel({
      state: 'completed',
      results: [
        { status: 'updated' },
        { status: 'action_required' },
        { status: 'action_required' },
      ],
    }).summary,
    '3 results · 2 need action'
  );
  assert.match(
    updateViewModel({ state: 'completed', results: [{ status: 'action_required' }] }).tip,
    /1 need action/
  );
  const held = updateViewModel({
    state: 'completed',
    results: [{ status: 'current' }, { status: 'held' }],
  });
  assert.equal(held.summary, '2 results · 1 held');
  assert.match(held.tip, /2 results, 1 held\./);
  // a Muse row whose catalog lagged the binary is named, never folded into clean success
  const catalog = updateViewModel({
    state: 'failed',
    results: [
      { status: 'updated' },
      {
        status: 'restart_failed',
        message:
          'The new models are not registered yet. Open Muse once on this computer, then run Update apps again.',
      },
    ],
  });
  assert.equal(catalog.summary, '2 results · 1 failed · 1 model not yet registered');
  assert.match(catalog.tip, /Last run failed: 2 results, 1 failed, 1 model not yet registered\./);
  assert.equal(
    updateViewModel({ state: 'completed', results: [{ status: 'updated' }] }).summary,
    '1 results'
  );
});

test('Home headers, amounts and the Antigravity warnings read the data truthfully (W2)', () => {
  const runs = (list) => list.map((r) => (r.strong ? `*${r.text}*` : r.text)).join('');
  const a = account({
    id: 'codex:a',
    email: 'a@example.test',
    isActive: true,
    windows: [window({ usedPercent: 9 })],
    capabilities: { codexProfile: 'a' },
  });
  const b = account({
    id: 'codex:b',
    email: 'b@example.test',
    windows: [
      window({ usedPercent: 99 }),
      {
        key: 'credits_balance',
        label: 'Extra usage credits',
        kind: 'balance',
        unit: 'credits',
        remaining: 62500,
      },
      {
        key: 'banked_resets_0',
        label: 'Banked resets',
        kind: 'balance',
        unit: 'resets',
        remaining: 1,
      },
    ],
    capabilities: { codexProfile: 'b' },
  });
  const c = account({
    id: 'codex:c',
    email: 'c@example.test',
    windows: [window({ usedPercent: 16 })],
    capabilities: { codexProfile: 'c' },
  });
  const vm = dashboardViewModel(data([a, b, c, claude('m', 'max', [window()])]), { now });
  const codex = section(vm, 'codex');
  assert.equal(runs(codex.metaRuns), '*3* accounts');
  assert.equal(codex.meta, '3 accounts');
  assert.equal(runs(section(vm, 'claude').metaRuns), '*1* account · desktop profiles');
  // Account switching was removed: Codex has no footer of its own.
  assert.deepEqual(codex.foot, { shown: false, warn: false, runs: [], words: [], when: '' });
  assert.equal(runs(codex.rows[1].amountsRuns), '*62.5K* credits · *1* banked');
  assert.equal(codex.rows[1].amountsLine, '62.5K credits · 1 banked');
  // one Antigravity account
  const ag = section(
    dashboardViewModel(
      data([
        account({
          id: 'antigravity:a',
          provider: 'antigravity',
          email: 'ag@example.test',
          windows: [window({ key: 'gemini-weekly', label: 'Gemini Models · Weekly' })],
          capabilities: {},
        }),
      ]),
      { now }
    ),
    'antigravity'
  );
  assert.equal(runs(ag.metaRuns), 'Google Antigravity CLI · *1* account');
  assert.deepEqual(ag.foot, { shown: false, warn: false, runs: [], words: [], when: '' });
  const leftover = section(
    dashboardViewModel(
      data([
        account({
          id: 'antigravity:a',
          provider: 'antigravity',
          email: 'ag@example.test',
          windows: [window({ key: 'gemini-weekly', label: 'Gemini Models · Weekly' })],
          capabilities: {},
        }),
      ]),
      { now, antigravityInventory: { nativeUpdatePaused: { installedVersion: '1.2.17' } } }
    ),
    'antigravity'
  );
  // Account switching and its managed runtime are retired: leftover markers show no footer.
  assert.deepEqual(leftover.foot, { shown: false, warn: false, runs: [], words: [], when: '' });
  const retiredRuntime = section(
    dashboardViewModel(
      data([
        account({
          id: 'antigravity:a',
          provider: 'antigravity',
          email: 'ag@example.test',
          windows: [window({ key: 'gemini-weekly', label: 'Gemini Models · Weekly' })],
          capabilities: {},
        }),
      ]),
      {
        now,
        antigravityInventory: {
          nativeUpdatePaused: { installedVersion: '1.2.17' },
          runtimeServiceProblem: {
            reason: 'missing-python-module',
            module: 'pyte',
            python: '3.14',
            builtFor: '3.13',
            exitStatus: null,
          },
        },
      }
    ),
    'antigravity'
  );
  assert.deepEqual(retiredRuntime.foot, { shown: false, warn: false, runs: [], words: [], when: '' });
});

test('hiding one of two accounts from the dashboard leaves only its row (Codex and Antigravity)', () => {
  const ag = (id) =>
    account({
      id: `antigravity:${id}`,
      provider: 'antigravity',
      email: `${id}@example.test`,
      windows: [window({ key: 'gemini-weekly', label: 'Gemini Models · Weekly' })],
      capabilities: {},
    });
  const accounts = [
    account({ id: 'codex:a', isActive: true }),
    account({ id: 'codex:b', email: 'b@example.test' }),
    ag('x'),
    ag('y'),
  ];
  const byList = data(accounts, {
    settings: { refreshIntervalSeconds: 60, hiddenAccountIds: ['codex:b', 'antigravity:y'] },
  });
  const vm = dashboardViewModel(byList, { now });
  const codex = section(vm, 'codex');
  const agy = section(vm, 'antigravity');
  // Home lists only the shown rows
  assert.deepEqual(
    codex.rows.map((row) => row.id),
    ['codex:a']
  );
  assert.deepEqual(
    agy.rows.map((row) => row.id),
    ['antigravity:x']
  );
  // the row's own flag (accounts[].hidden) leaves Home the same way
  const byFlag = dashboardViewModel(
    data(accounts.map((a) => (a.id === 'antigravity:y' ? { ...a, hidden: true } : a))),
    { now }
  );
  assert.deepEqual(
    section(byFlag, 'antigravity').rows.map((row) => row.id),
    ['antigravity:x']
  );
  // hidden only from the tray: Home keeps both rows
  const trayOnly = dashboardViewModel(
    data(accounts.map((a) => (a.id === 'antigravity:y' ? { ...a, trayHidden: true } : a))),
    { now }
  );
  assert.equal(section(trayOnly, 'antigravity').rows.length, 2);
});

test('provider cards carry the concept footer, plan note and shared pack expiry without inventing readings (W2)', () => {
  const qwen = account({
    id: 'qwen:a',
    provider: 'qwen',
    email: 'q@example.test',
    plan: 'pro',
    platform: 'windows',
    status: 'cached',
    sampledAt: at(-2),
    windows: [
      window({
        key: 'monthly',
        label: 'Monthly',
        usedPercent: 25.061,
        windowMinutes: null,
        used: 45109.83,
        limit: 180000,
        unit: 'credits',
      }),
      window({
        key: 'subscription',
        label: 'Plan subscription',
        usedPercent: null,
        remainingPercent: null,
        expiresAt: at(60 * 24 * 19),
      }),
      window({
        key: 'addon-pack-1',
        label: 'Additional credit pack 1',
        kind: 'balance',
        usedPercent: null,
        remaining: 20000,
        limit: 20000,
        unit: 'credits',
        expiresAt: at(60 * 24 * 7),
      }),
      window({
        key: 'addon-pack-2',
        label: 'Additional credit pack 2',
        kind: 'balance',
        usedPercent: null,
        remaining: 0,
        limit: 20000,
        unit: 'credits',
        expiresAt: at(60 * 24 * 7),
      }),
    ],
  });
  const muse = account({
    id: 'muse:a',
    provider: 'muse',
    email: 'm@example.test',
    plan: 'Muse Code High Usage',
    platform: 'mac',
    status: 'cached',
    sampledAt: at(-120),
    windows: [
      window({ key: 'weekly', label: 'Weekly', usedPercent: null, remainingPercent: null }),
    ],
  });
  const kimi = account({
    id: 'kimi-code:a',
    provider: 'kimi-code',
    email: 'k@example.test',
    plan: null,
    status: 'needs_sign_in',
    windows: [window({ key: 'weekly', label: 'Weekly' })],
  });
  const [k, m, q] = ['kimi-code', 'muse', 'qwen'].map((p) =>
    dashboardViewModel(data([qwen, muse, kimi]), { now }).cards.find((card) => card.provider === p)
  );
  assert.equal(q.plan, 'Pro');
  assert.equal(q.flag, '');
  assert.equal(q.sampled, 'sampled 2m ago');
  assert.equal(q.platform, 'Windows');
  assert.match(q.planNote, /^Plan subscription ends /);
  assert.match(q.packsNote, /^All 2 packs expire /);
  assert.equal(
    q.amounts.every((row) => !/Expires/.test(row.sub)),
    true,
    'the shared expiry is said once'
  );
  assert.equal(q.meters[0].amount, '45.11K of 180,000 credits');
  // the provider's own name is not repeated as the plan; an old sample is flagged, an unread window stays unavailable
  assert.equal(m.plan, 'High Usage');
  assert.equal(m.flag, 'Stale');
  assert.equal(m.meters.length, 1);
  assert.equal(m.meters[0].hasValue, false);
  assert.equal(m.meters[0].naText, 'Unavailable');
  assert.equal(k.plan, '');
  assert.equal(k.flag, 'Sign-in needed');
});

test('Details carries the row\'s plain status with no live-login mark (W2)', () => {
  const a = account({
    id: 'codex:a',
    email: 'a@example.test',
    isActive: true,
    windows: [window({ usedPercent: 9 })],
    capabilities: { codexProfile: 'a' },
  });
  const b = account({
    id: 'codex:b',
    email: 'b@example.test',
    windows: [window({ usedPercent: 99 })],
    capabilities: { codexProfile: 'b' },
  });
  const details = detailsViewModel(data([a, b]), 'codex:b', { now });
  assert.equal(details.subLead, 'Codex · Pro');
  assert.equal(details.state, 'Live');
  assert.equal(details.sub, 'Codex · Pro · Live');
  for (const key of ['active', 'activeLabel', 'platform', 'switchable', 'canSwitch', 'canActivate', 'activateKind', 'confirm', 'confirmRuns'])
    assert.equal(key in details, false, key);
  const live = detailsViewModel(data([a, b]), 'codex:a', { now });
  assert.equal(live.state, 'Live');
  assert.equal('active' in live, false);
});

test('F6: a reading sampled before a reset that has passed shows "Reset at … · new reading pending", never the old percent or 0%', async () => {
  const { pendingReset, currentUsedPercent } = await import('../public/view-model.mjs');
  const passed = window({
    key: 'five_hour',
    label: 'Five-hour usage',
    windowMinutes: 300,
    usedPercent: 88,
    remainingPercent: 12,
    resetAt: at(-30),
  });
  const before = claude('pending', 'max', [
    passed,
    window({ usedPercent: 40, remainingPercent: 60 }),
  ]);
  before.sampledAt = at(-45);
  const vm = dashboardViewModel(data([before]), { now });
  const cell = section(vm, 'claude').rows[0].cells[0];
  assert.equal(pendingReset(before, passed, now), true);
  assert.equal(currentUsedPercent(before, passed, now), null);
  assert.equal(cell.hasValue, false);
  assert.equal(cell.valueText, '');
  assert.equal(cell.value, 0);
  assert.match(cell.naText, /^Reset at \S/);
  assert.equal(cell.naSub, 'New reading pending');
  assert.match(cell.resetExact, /^Reset at .* · new reading pending$/);
  assert.doesNotMatch(JSON.stringify(cell), /88|"0%"/);
  // the weekly window has not reset: its reading stays
  assert.equal(section(vm, 'claude').rows[0].cells[1].valueText, '40');

  // sampled after the reset: a real new reading, shown as usual
  const after = { ...before, sampledAt: at(-10) };
  assert.equal(pendingReset(after, passed, now), false);
  assert.equal(meterView(after, passed, { now }).valueText, '88');
  // the window's own sample time comes first
  assert.equal(pendingReset(after, { ...passed, sampledAt: at(-40) }, now), true);
  assert.equal(pendingReset(before, { ...passed, sampledAt: at(-5) }, now), false);
  // unknown sample time: pending
  assert.equal(pendingReset({ ...before, sampledAt: null }, passed, now), true);
  // a reset still ahead is not pending
  assert.equal(pendingReset(before, { ...passed, resetAt: at(30) }, now), false);
  // amounts, unlimited and switched-off windows are left alone
  assert.equal(pendingReset(before, { ...passed, kind: 'spend' }, now), false);
  assert.equal(pendingReset(before, { ...passed, unlimited: true }, now), false);
  assert.equal(pendingReset(before, { ...passed, enabled: false }, now), false);
  // Details reads the same
  const details = detailsViewModel(data([before]), 'claude:pending', { now });
  const meter = details.meters.find((m) => m.key === 'claude:pending|five_hour');
  assert.equal(meter.hasValue, false);
  assert.equal(meter.naSub, 'New reading pending');
});

test('F6: a Codex window pending its reset shows no stale reading', () => {
  const pendingWeek = window({ usedPercent: 99, remainingPercent: 1, resetAt: at(-5) });
  const active = account({
    id: 'codex:a',
    email: 'a@example.test',
    isActive: true,
    sampledAt: at(-20),
    windows: [pendingWeek],
    capabilities: { codexProfile: 'a' },
  });
  const other = account({
    id: 'codex:b',
    email: 'b@example.test',
    windows: [window({ usedPercent: 10, remainingPercent: 90 })],
    capabilities: { codexProfile: 'b' },
  });
  const vm = dashboardViewModel(data([active, other]), { now });
  const codex = section(vm, 'codex');
  const weekly = codex.rows[0].cells.at(-1);
  assert.equal(weekly.hasValue, false);
  assert.equal(weekly.naSub, 'New reading pending');
  assert.doesNotMatch(JSON.stringify(weekly), /99/);
});

test('a limit of 100 with no unit only restates the percent, so cards show no "N of 100" caption', () => {
  const kimi = account({
    id: 'kimi-code:a',
    provider: 'kimi-code',
    email: 'k@example.test',
    windows: [
      window({
        key: '5h',
        label: '5 hours',
        windowMinutes: 300,
        usedPercent: 99,
        remainingPercent: 1,
        used: 99,
        limit: 100,
        unit: null,
      }),
      window({
        key: 'weekly',
        label: 'Weekly',
        usedPercent: 20,
        remainingPercent: 80,
        used: 20,
        limit: 100,
        unit: null,
      }),
    ],
  });
  const card = dashboardViewModel(data([kimi]), { now }).cards[0];
  assert.deepEqual(
    card.meters.map((m) => m.amount),
    ['', '']
  );
  // another provider with the same percent-scale window loses its caption too
  assert.equal(
    meterView(
      account(),
      window({ usedPercent: 50, remainingPercent: 50, used: 50, limit: 100, unit: null }),
      { now }
    ).amount,
    ''
  );
  // counts that carry real information stay: another limit, or a named unit
  assert.equal(
    meterView(account(), window({ used: 340, limit: 500, unit: 'requests' }), { now }).amount,
    '340 of 500 requests'
  );
  assert.equal(
    meterView(account(), window({ used: 50, limit: 100, unit: 'requests' }), { now }).amount,
    '50 of 100 requests'
  );
});

test('Home Claude rows say which computer needs a sign-in before Open (fake profiles)', () => {
  const needs = {
    ...claude('fake-one', 'max', [window()]),
    status: 'cached',
    signInNeeded: ['windows'],
  };
  const vm = dashboardViewModel(data([needs]), { now });
  const r = section(vm, 'claude').rows.find((x) => x.id === 'claude:fake-one');
  assert.equal(r.status, 'Sign-in needed on Windows');
  assert.match(r.meta, /· Sign-in needed on Windows$/);
  const both = dashboardViewModel(
    data([
      {
        ...claude('fake-two', 'pro', []),
        status: 'needs_sign_in',
        signInNeeded: ['windows', 'mac'],
      },
    ]),
    { now }
  );
  const r2 = section(both, 'claude').rows.find((x) => x.id === 'claude:fake-two');
  assert.equal(r2.meta, 'Pro · Sign-in needed on Mac and Windows');
  const plain = dashboardViewModel(data([claude('fake-three', 'max', [window()])]), { now });
  assert.doesNotMatch(
    section(plain, 'claude').rows.find((x) => x.id === 'claude:fake-three').meta,
    /Sign-in/
  );
});

test('wordsOf splits runs into wrap units for the touch layouts, keeping weight and tone', () => {
  assert.deepEqual(wordsOf([]), []);
  assert.deepEqual(wordsOf(null), []);
  assert.deepEqual(wordsOf([{ text: '4', strong: true, tone: '' }]), [
    { text: '4', strong: true, tone: '' },
  ]);
  assert.deepEqual(
    wordsOf([
      { text: '99% used', strong: true, tone: 'warn' },
      { text: ', above the 95% switch point.  Activate anyway?' },
    ]),
    [
      { text: '99%', strong: true, tone: 'warn' },
      { text: 'used', strong: true, tone: 'warn' },
      { text: ',', strong: false, tone: '' },
      { text: 'above', strong: false, tone: '' },
      { text: 'the', strong: false, tone: '' },
      { text: '95%', strong: false, tone: '' },
      { text: 'switch', strong: false, tone: '' },
      { text: 'point.', strong: false, tone: '' },
      { text: 'Activate', strong: false, tone: '' },
      { text: 'anyway?', strong: false, tone: '' },
    ]
  );
});

test('sections carry words next to runs for the touch layouts', () => {
  const vm = dashboardViewModel(data([claude('fake-one', 'max', [window()])]), { now });
  const claudeSection = section(vm, 'claude');
  assert.deepEqual(claudeSection.metaWords, wordsOf(claudeSection.metaRuns));
  assert.ok(claudeSection.metaWords.length > claudeSection.metaRuns.length);
  assert.deepEqual(claudeSection.foot.words, []);
});

test('antigravity columns carry single-line short labels for the stacked 2x2 grid', () => {
  const agWindow = (key, label, windowMinutes) =>
    window({ key, label, windowMinutes, usedPercent: 10, remainingPercent: 90 });
  const vm = dashboardViewModel(
    data([
      account({
        id: 'antigravity:a',
        provider: 'antigravity',
        email: 'ag@example.test',
        capabilities: {},
        antigravityPlan: { quotaPolicy: 'shared', thirdPartyModels: true },
        windows: [
          agWindow('cli-gemini-5h', 'Gemini Models · 5-hour', 300),
          agWindow('cli-gemini-weekly', 'Gemini Models · Weekly', 10080),
          agWindow('cli-3p-5h', 'Claude and GPT models · 5-hour', 300),
          agWindow('cli-3p-weekly', 'Claude and GPT models · Weekly', 10080),
        ],
      }),
    ]),
    { now }
  );
  const columns = section(vm, 'antigravity').columns;
  assert.deepEqual(
    columns.map((col) => col.shortLabel),
    ['T3 Gemini 5hr', 'T3 Gemini wk', 'T3 Claude GPT 5hr', 'T3 Claude GPT wk']
  );
  // the full labels stay for the table heads and Details
  assert.deepEqual(
    columns.map((col) => col.label),
    ['Gemini 5-hour, in T3 (Antigravity CLI)', 'Gemini weekly, in T3 (Antigravity CLI)', 'Claude and GPT 5-hour, in T3 (Antigravity CLI)', 'Claude and GPT weekly, in T3 (Antigravity CLI)']
  );
});


test('hidden server rows stay in the inclusive model and Details without changing Home or the DTO', () => {
  const active = account({ isActive: true, hidden: true });
  const other = account({ id: 'codex:two', hidden: true, capabilities: { codexProfile: 'two' } });
  const dto = data([active, other], { settings: {
    hiddenProviders: ['codex'], hiddenAccountIds: [active.id, other.id],
    trayHiddenProviders: ['codex'], trayHiddenAccountIds: [other.id],
  } });
  const before = structuredClone(dto);
  assert.equal(section(dashboardViewModel(dto, { now }), 'codex'), undefined);
  const inclusive = section(dashboardViewModel(dto, { now, includeHidden: true }), 'codex');
  assert.deepEqual(inclusive.rows.map((row) => row.id), [active.id, other.id]);
  assert.equal('active' in inclusive.rows[0], false);
  assert.equal('active' in detailsViewModel(dto, active.id, { now }), false);
  assert.equal('active' in detailsViewModel(dto, other.id, { now }), false);
  assert.deepEqual(dto, before);
});

test('Codex Home lists only the shown rows and names no live account', () => {
  const active = account({ isActive: true, hidden: true, windows: [window({ usedPercent: 98 })] });
  const next = account({ id: 'codex:next', email: 'next@example.test', hidden: true,
    capabilities: { codexProfile: 'next' }, windows: [window({ usedPercent: 12 })] });
  const visible = account({ id: 'codex:visible', email: 'visible@example.test',
    capabilities: { codexProfile: 'visible' }, windows: [window({ usedPercent: 30 })] });
  const dto = data([active, next, visible]);
  const home = section(dashboardViewModel(dto, { now }), 'codex');
  assert.deepEqual(home.rows.map(row => row.id), [visible.id]);
  assert.equal(home.meta, '1 account');
  assert.equal('activeId' in home, false);
  assert.equal('activeLabel' in home, false);
  assert.doesNotMatch(home.meta, /active/i);
  assert.equal(home.foot.shown, false);
});

test('Home rows and Details carry the computer label with no live-login mark', () => {
  for (const host of ['mac', 'nas1']) {
    const active = account({ isActive: true, platform: 'mac', host });
    const legacy = account({ id: 'codex:legacy', capabilities: { codexProfile: 'legacy' } });
    const dto = data([active, legacy]);
    const rows = section(dashboardViewModel(dto, { now }), 'codex').rows;
    assert.equal(rows[0].platform, host === 'mac' ? 'Mac' : 'Nas1');
    assert.equal('activeLabel' in rows[0], false);
    assert.equal('active' in rows[0], false);
    assert.equal('active' in rows[1], false);
    assert.equal(detailsViewModel(dto, active.id, { now }).state, 'Live');
  }
});

test('cached amounts keep values, window sample age and honest passed expiries', () => {
  const a = account({ status: 'ok', sampledAt: at(-1) });
  const credit = { key: 'credits_balance', label: 'Credits', kind: 'balance', unit: 'credits', remaining: 250,
    status: 'cached', sampledAt: at(-180), expiresAt: at(-20) };
  const amount = amountView(a, credit, now);
  assert.equal(amount.value, '250 credits');
  assert.match(amount.sub, /^Reported expiry passed .*cached, sampled 3h 0m ago$/);
  assert.doesNotMatch(amount.sub, /Expires |plan.*end/i);
  const banked = n => ({ ...credit, key: `banked_resets_${n}`, unit: 'resets', remaining: n });
  const dto = data([{ ...a, windows: [credit, banked(1), banked(2)] }]);
  const line = section(dashboardViewModel(dto, { now }), 'codex').rows[0].amountsLine;
  assert.match(line, /^250 credits · 3 banked · cached, sampled 3h 0m ago$/);
  assert.equal(detailsViewModel(dto, a.id, { now }).amounts.length, 3);
  const fallback = amountView({ ...a, status: 'cached', sampledAt: at(-120) }, { ...credit, sampledAt: null }, now);
  assert.match(fallback.sub, /cached, sampled 2h 0m ago/);
  assert.match(amountView(a, { ...credit, expiresAt: at(60) }, now).sub, /^Expires /);
  const live = amountView(a, { ...credit, status: 'ok', expiresAt: null }, now);
  assert.equal(live.sub, '');
});

test('resetClock compares calendar days in the display zone across browser midnight', () => {
  const savedZone = getDisplayTimeZone();
  const savedTZ = process.env.TZ;
  process.env.TZ = 'UTC';
  try {
    setDisplayTimeZone('America/Los_Angeles');
    const time = '2026-10-02T00:30:00Z';
    assert.equal(resetClock(time, Date.parse('2026-10-01T23:30:00Z')),
      displayFormat({ hour: 'numeric', minute: '2-digit' }).format(new Date(time)));
    setDisplayTimeZone('Asia/Tokyo');
    assert.equal(resetClock('2026-10-01T15:30:00Z', Date.parse('2026-10-01T14:30:00Z')),
      displayFormat({ weekday: 'short', month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' }).format(new Date('2026-10-01T15:30:00Z')));
    assert.match(resetClock('2027-01-01T15:30:00Z', Date.parse('2026-01-01T15:30:00Z')), /Jan/);
  } finally {
    setDisplayTimeZone(savedZone);
    if (savedTZ === undefined) delete process.env.TZ; else process.env.TZ = savedTZ;
  }
});

test('Claude model-scoped weeklies get their own columns; the Weekly column is the aggregate only', () => {
  const a = claude('models', 'pro', [window({ key: 'seven_day_opus', label: 'Weekly Opus usage', usedPercent: 44 }),
    window({ key: 'seven_day_sonnet', label: 'Weekly Sonnet usage', usedPercent: 22 })]);
  let dto = data([a]);
  const sec = section(dashboardViewModel(dto, { now }), 'claude');
  assert.deepEqual(sec.columns.map((c) => c.label), ['Opus', 'Sonnet']);
  assert.equal(sec.rows[0].cells[0].valueText, '44');
  assert.equal(sec.rows[0].cells[1].valueText, '22');
  assert.equal(detailsViewModel(dto, a.id, { now }).meters.length, 2);
  dto = data([{ ...a, windows: [...a.windows, window({ usedPercent: 18 })] }]);
  const wide = section(dashboardViewModel(dto, { now }), 'claude');
  assert.deepEqual(wide.columns.map((c) => c.label), ['Weekly', 'Opus', 'Sonnet']);
  assert.equal(wide.rows[0].cells[0].value, 18);
});

test('Antigravity short labels abbreviate only canonical quota keys', () => {
  for (const [key, label] of Object.entries({ 'cli-gemini-5h': 'T3 Gemini 5hr', 'cli-gemini-weekly': 'T3 Gemini wk',
    'cli-3p-5h': 'T3 Claude GPT 5hr', 'cli-3p-weekly': 'T3 Claude GPT wk', 'gemini-5h': 'App Gemini 5hr',
    'gemini-weekly': 'App Gemini wk', '3p-5h': 'App Claude GPT 5hr', '3p-weekly': 'App Claude GPT wk' })) {
    assert.equal(shortWindowLabel('antigravity', { key }), label);
  }
  assert.equal(shortWindowLabel('antigravity', { key: 'future-weekly', label: 'Future weekly' }), 'Future weekly');
  assert.equal(shortWindowLabel('antigravity', { key: 'gemini-new-5h', label: 'New Gemini quota' }), 'New Gemini quota');
});

test('refreshing chrome omits an unknown count but retains a real zero and hidden accounts', () => {
  for (const dto of [null, {}, { accounts: null }]) assert.equal(chromeView(dto, { refreshing: true }).statusStrong, '');
  assert.equal(chromeView({ accounts: [] }, { refreshing: true }).statusStrong, '0 accounts');
  assert.equal(chromeView({ accounts: [account({ hidden: true })] }, { refreshing: true }).statusStrong, '1 accounts');
});

test('the entitlement class decides the Max gate before the display name', () => {
  const ultra = { provider: 'claude', plan: 'Ultra', planClass: 'max' };
  assert.equal(isMaxPlan(ultra), true, 'a Max-class Ultra gates on the class, not the name');
  const proNamedMax = { provider: 'claude', plan: 'Max 20x', planClass: 'pro' };
  assert.equal(isMaxPlan(proNamedMax), false, 'a Pro class is decisive even when the name says Max');
  assert.equal(isMaxPlan({ provider: 'claude', plan: 'claude-max-20x' }), true,
    'without a class the display name still gates');
  assert.equal(isMaxPlan({ provider: 'claude', plan: 'Ultra', planClass: null }), false,
    'a null class falls back to the name, and Ultra is not Max');
  assert.equal(isMaxPlan({ provider: 'codex', plan: 'Pro', planClass: 'max' }), false,
    'only Claude rows gate');
});

test('Claude columns are dynamic: no 5-hour column without a five_hour window, scoped weeklies get columns, missing cells are empty', () => {
  const weeklyOnly = claude('weekly-only', 'pro', [window()]);
  let vm = dashboardViewModel(data([weeklyOnly]), { now });
  assert.deepEqual(section(vm, 'claude').columns.map((c) => c.key), ['weekly']);
  // mixed accounts: one reports five_hour, the other does not; the other gets an empty cell, not "Unavailable"
  const withFive = claude('with-five', 'pro', [
    window({ key: 'five_hour', label: 'Five-hour usage', windowMinutes: 300 }),
    window(),
  ]);
  vm = dashboardViewModel(data([withFive, claude('without-five', 'pro', [window()])]), { now });
  const sec = section(vm, 'claude');
  assert.deepEqual(sec.columns.map((c) => c.key), ['five', 'weekly']);
  assert.equal(sec.rows[0].cells[0].hasValue, true);
  assert.equal(sec.rows[1].cells[0].key, '');
  assert.equal(sec.rows[1].cells[0].hasValue, false);
  assert.equal(sec.rows[1].cells[0].naText, '');
  // weekly-scoped models reported across accounts, first-seen order, short labels from window labels
  const scoped = claude('scoped', 'pro', [
    window(),
    window({ key: 'seven_day_opus', label: 'Weekly Opus usage', usedPercent: 44, remainingPercent: 56 }),
    window({ key: 'seven_day_sonnet', label: 'Weekly Sonnet usage', usedPercent: 22, remainingPercent: 78 }),
  ]);
  const plain = claude('plain', 'pro', [window()]);
  vm = dashboardViewModel(data([scoped, plain]), { now });
  const sec2 = section(vm, 'claude');
  assert.deepEqual(sec2.columns.map((c) => c.label), ['Weekly', 'Opus', 'Sonnet']);
  assert.deepEqual(sec2.columns.map((c) => c.key), ['weekly', 'seven_day_opus', 'seven_day_sonnet']);
  assert.equal(sec2.rows[0].cells[1].valueText, '44');
  assert.equal(sec2.rows[0].cells[1].key, 'claude:scoped|seven_day_opus');
  assert.equal(sec2.rows[0].cells[2].valueText, '22');
  // an account missing a shown scoped column gets an empty cell, never a missing-data meter
  assert.equal(sec2.rows[1].cells[1].key, '');
  assert.equal(sec2.rows[1].cells[1].naText, '');
  // total meter columns are capped at 6
  const many = ['opus', 'sonnet', 'haiku', 'fablex', 'model3', 'model4'].map((slug) =>
    window({ key: `seven_day_${slug}`, label: `Weekly ${slug[0].toUpperCase()}${slug.slice(1)} usage` })
  );
  const wide = claude('wide', 'pro', [window(), ...many]);
  const capped = section(dashboardViewModel(data([wide]), { now }), 'claude');
  assert.equal(capped.columns.length, 6);
});

test('reset grants append refill targets from clears; session_reset_allowance is an amount with next-available text', () => {
  const acct = claude('grants', 'max', [window()]);
  const grant = (clears) => ({
    key: 'reset_credit_session_grant_1',
    label: 'Session reset grant 1',
    kind: 'balance',
    unit: 'resets',
    used: 1,
    limit: 2,
    remaining: 1,
    expiresAt: at(60 * 24 * 20),
    clears,
  });
  // summary line (value + suffix) is unchanged; refill targets append in dynamic words
  const both = amountView(acct, grant(['five_hour', 'seven_day']), now);
  assert.equal(both.value, '1');
  assert.equal(both.unit, 'of 2 resets used');
  assert.match(both.sub, /refills session \+ weekly/);
  const opus = amountView(acct, grant(['seven_day_opus']), now);
  assert.match(opus.sub, /refills Opus weekly/);
  const overage = amountView(acct, grant(['seven_day_overage_included']), now);
  assert.match(overage.sub, /refills Fable included usage/);
  // no Fable clears key exists: a grant never reads as refilling Fable itself
  const fableGrant = amountView(acct, grant(['seven_day_fable']), now);
  assert.doesNotMatch(fableGrant.sub, /Fable/);
  const without = amountView(acct, grant(undefined), now);
  assert.doesNotMatch(without.sub, /refills/);
  // session_reset_allowance: an amount (never a meter) carrying the next-available reset
  const allowance = {
    key: 'session_reset_allowance',
    label: 'Weekly session reset',
    kind: 'balance',
    unit: 'resets',
    remaining: 1,
    limit: 2,
    resetAt: at(60 * 24 * 3),
  };
  const view = amountView(acct, allowance, now);
  assert.equal(view.value, '1 reset');
  assert.match(view.sub, /Next available/);
  const details = detailsViewModel(data([{ ...acct, windows: [...acct.windows, allowance] }]), acct.id, { now });
  assert.equal(details.meters.some((m) => m.key === `${acct.id}|session_reset_allowance`), false);
  assert.equal(details.amounts.some((a) => a.key === `${acct.id}|session_reset_allowance`), true);
});

test('the switching-era Active mark is gone: no live-login field or Active word survives', () => {
  const liveCodex = account({ isActive: true, windows: [window({ usedPercent: 9 })] });
  const liveAntigravity = account({
    id: 'antigravity:profile:main',
    provider: 'antigravity',
    email: 'main@example.test',
    platform: 'ubuntu',
    windows: [window({ key: 'cli-gemini-weekly', label: 'Gemini Models · Weekly', usedPercent: 7 })],
    capabilities: { antigravityProfileId: 'main' },
  });
  const inventory = {
    schemaVersion: 1,
    hostId: 'ubuntu',
    profiles: [{
      id: 'main', email: 'main@example.test', plan: 'Google AI Pro', hostId: 'ubuntu',
      available: true, selected: true, verifiedAt: at(-1),
    }],
  };
  const dto = data([liveCodex, liveAntigravity, claude('max', 'max', [window({ usedPercent: 20 })])]);
  const vm = dashboardViewModel(dto, { now, antigravityInventory: inventory });
  assert.deepEqual(vm.sections.map((s) => s.id), ['claude', 'codex', 'antigravity']);
  for (const section of vm.sections) {
    assert.equal('activeId' in section, false, section.id);
    assert.equal('activeLabel' in section, false, section.id);
    assert.doesNotMatch(section.meta, /active/i, section.id);
    assert.doesNotMatch(JSON.stringify(section.metaRuns), /active/i, section.id);
    for (const row of section.rows) {
      assert.equal('active' in row, false, `${section.id} ${row.id}`);
      assert.equal('activeLabel' in row, false, `${section.id} ${row.id}`);
    }
  }
  assert.equal(section(vm, 'codex').meta, '1 account');
  for (const id of [liveCodex.id, liveAntigravity.id]) {
    const details = detailsViewModel(dto, id, { now });
    assert.equal('active' in details, false, id);
    assert.equal('activeLabel' in details, false, id);
    assert.equal('platform' in details, false, id);
    assert.doesNotMatch(details.state, /Active/, id);
    assert.equal(details.state, 'Live', id);
  }
});

test('an account name is the heading and its email the line under it, on Home rows, cards and Details', () => {
  // the rule
  assert.deepEqual(accountName({ label: 'Work', email: 'w@example.test', providerLabel: 'Codex' }), { heading: 'Work', email: 'w@example.test', named: true });
  assert.deepEqual(accountName({ label: 'W@Example.test', email: 'w@example.test' }), { heading: 'w@example.test', email: '', named: false });
  assert.deepEqual(accountName({ label: 'Cursor', email: null, providerLabel: 'Cursor' }), { heading: 'Cursor', email: '', named: false });
  assert.deepEqual(accountName({ label: 'Cursor', email: null, ownerEmail: 'c@example.test', providerLabel: 'Cursor' }), { heading: 'c@example.test', email: '', named: false });
  assert.deepEqual(accountName({ label: 'Key 9f2c41d0', email: null, providerLabel: 'OpenCode Go' }), { heading: 'Key 9f2c41d0', email: '', named: true });
  // the provider's email wins over the owner's
  assert.equal(accountName({ label: 'Work', email: 'real@example.test', ownerEmail: 'typed@example.test' }).email, 'real@example.test');
  assert.deepEqual(accountName({}), { heading: 'Account identity unavailable', email: '', named: false });
  const vm = dashboardViewModel(
    data([
      account({ id: 'codex:work', label: 'Work', email: 'w@example.test' }),
      account({ id: 'codex:plain', label: 'p@example.test', email: 'p@example.test' }),
      account({ id: 'opencode-go:acct:0123abcd', provider: 'opencode-go', providerLabel: 'OpenCode Go', label: 'Account 2', email: null, ownerEmail: 'go@example.test', capabilities: {} }),
    ]),
    { now }
  );
  const codex = section(vm, 'codex');
  const byId = Object.fromEntries(codex.rows.map((r) => [r.id, r]));
  assert.deepEqual([byId['codex:work'].email, byId['codex:work'].subEmail], ['Work', 'w@example.test']);
  assert.deepEqual([byId['codex:plain'].email, byId['codex:plain'].subEmail], ['p@example.test', '']);
  const card = vm.cards.find((c) => c.id === 'opencode-go:acct:0123abcd');
  assert.deepEqual([card.identity, card.identitySub], ['Account 2', 'go@example.test']);
  const details = detailsViewModel(data([account({ id: 'codex:work', label: 'Work', email: 'w@example.test' })]), 'codex:work', { now });
  assert.equal(details.title, 'Work');
  assert.deepEqual(details.facts[0], { label: 'Email', value: 'w@example.test', mono: false });
});

test('Mistral Vibe shows the $300 Vibe budget as its headline meter bar and the $30 API budget as a side line', () => {
  const mistral = account({
    id: 'mistral:acct:11111111',
    provider: 'mistral',
    providerLabel: 'Mistral Vibe',
    label: 'Mistral Vibe',
    email: null,
    plan: 'Individual',
    capabilities: {},
    windows: [
      window({
        key: 'vibe-monthly',
        label: 'Vibe monthly',
        kind: 'rate_limit',
        usedPercent: 6.25,
        remainingPercent: 93.75,
        resetAt: '2026-11-01T00:00:00Z',
        windowMinutes: null,
        used: 18.75,
        limit: 300,
        unit: 'USD',
      }),
      window({
        key: 'api-monthly',
        label: 'API monthly',
        kind: 'spend',
        usedPercent: 12.5,
        remainingPercent: 87.5,
        resetAt: '2026-11-01T00:00:00Z',
        windowMinutes: null,
        used: 3.75,
        limit: 30,
        unit: 'USD',
      }),
    ],
  });
  assert.equal(period(mistral.windows[0]), 'month');
  assert.equal(period(mistral.windows[1]), 'month');
  const vm = dashboardViewModel(data([mistral]), { now });
  const card = vm.cards.find((c) => c.provider === 'mistral');
  assert.ok(card);
  assert.equal(card.label, 'Mistral Vibe');
  assert.equal(card.plan, 'Individual');
  assert.equal(card.meters.length, 1);
  assert.equal(card.meters[0].label, 'Vibe monthly');
  assert.equal(card.meters[0].valueText, '6.25');
  assert.equal(card.meters[0].amount, '18.75 of 300 USD');
  assert.equal(card.amounts.length, 1);
  assert.equal(card.amounts[0].label, 'API monthly');
  assert.equal(card.amounts[0].value, '$3.75');
  assert.equal(card.amounts[0].unit, 'of $30.00 spent');
  assert.match(card.amounts[0].sub, /^Resets /);
});

test('D2: a row whose reading is not live says why and how old, and an unknown age adds nothing', () => {
  const failed = account({ id: 'codex:failed', status: 'error', sampledAt: at(-200), fetchedAt: at(-200) });
  const unknown = account({ id: 'codex:unknown', status: 'unavailable', sampledAt: null, fetchedAt: null });
  const rows = section(dashboardViewModel(data([failed, unknown]), { now }), 'codex').rows;
  assert.equal(rows.find((row) => row.id === 'codex:failed').meta, 'Pro · Ubuntu · Refresh failed · 3h 20m ago');
  assert.equal(rows.find((row) => row.id === 'codex:unknown').meta, 'Pro · Ubuntu · Unavailable');
});
