// The page tables live in the wasm runtime; install the seam from their canonical files before any call.
import { installWasmSeam } from './wasm-seam-stub.mjs';

installWasmSeam();

import test from 'node:test';
import assert from 'node:assert/strict';
import {
  ACCOUNTS_VIEW_VERSION,
  LIVE,
  accountsViewModel,
  updateResultsView,
  transportOf,
  transportNote,
  refreshFromPosition,
  refreshPosition,
  gate,
  flowView,
  lineView,
  networkView,
  devicesView,
  claudeDefaultProfile,
  trustedNote,
  installView,
} from '../public/accounts-view.mjs';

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
  label: 'one',
  email: 'one@example.test',
  plan: 'pro',
  platform: 'ubuntu',
  source: 'Codex saved login on Ubuntu',
  status: 'ok',
  message: null,
  fetchedAt: at(-1),
  sampledAt: at(-1),
  isActive: false,
  windows: [window()],
  capabilities: { codexProfile: 'one', claudeProfileId: null, claudePlatforms: [] },
  ...overrides,
});
const claude = (id, extra = {}) =>
  account({
    id: `claude:${id}`,
    provider: 'claude',
    providerLabel: 'Claude',
    label: `Claude ${id}`,
    email: `${id}@example.test`,
    plan: 'max',
    platform: 'mac',
    capabilities: { codexProfile: null, claudeProfileId: id, claudePlatforms: ['mac', 'windows'] },
    ...extra,
  });
const data = (accounts, extra = {}) => ({
  schemaVersion: 1,
  updatedAt: at(0),
  settings: { refreshIntervalSeconds: 60 },
  accounts,
  ...extra,
});
const all = (vm) => [...vm.colA, ...vm.colB];
const provider = (vm, id) => all(vm).find((p) => p.id === id);
const row = (vm, id) =>
  all(vm)
    .flatMap((p) => p.rows)
    .find((r) => r.id === id);

// The server's facts per provider (providers[] in the dashboard response), as the round-2 base reports them.
const KINDS = {
  claude: 'desktop-profile',
  codex: 'device-code',
  antigravity: 'supervised-cli',
  cursor: 'app-session',
  muse: 'device-code',
  'kimi-code': 'api-key',
  qwen: 'browser-session',
  zai: 'api-key',
  'opencode-go': 'api-key',
};
const entry = (id, over = {}) => ({
  id,
  label: id,
  longLabel: id,
  iconKey: id,
  order: 0,
  visible: true,
  accountCount: 0,
  switchable: ['codex', 'antigravity'].includes(id),
  signIn: {
    kind: KINDS[id],
    label: '',
    platforms: ['ubuntu'],
    secureTransportRequired: true,
    available: true,
    unavailableReason: null,
    ...(over.signIn || {}),
  },
  extras: null,
  capabilities: {
    multiAccount: !['cursor', 'muse', 'qwen'].includes(id),
    add: true,
    signInAgain: KINDS[id] !== 'api-key',
    replaceKey: KINDS[id] === 'api-key',
    remove: true,
    recheck: !['codex', 'claude', 'antigravity'].includes(id),
    activate: false,
    autoSwitch: false,
    openApp: [],
    ...(over.capabilities || {}),
  },
  ...Object.fromEntries(
    Object.entries(over).filter(([k]) => !['signIn', 'capabilities'].includes(k))
  ),
});
const providers = (over = {}) => Object.keys(KINDS).map((id) => entry(id, over[id] || {}));
const reg = (id, provider, over = {}) => ({
  id,
  provider,
  label: id,
  email: null,
  platform: 'ubuntu',
  credential: null,
  hidden: false,
  lifecycle: { state: 'ready', jobId: null },
  removeRefusal: null,
  ...over,
  actions: {
    signInAgain: true,
    replaceKey: false,
    remove: true,
    open: [],
    recheck: false,
    ...(over.actions || {}),
  },
});
const registry = (accounts, trash = []) => ({ providers: [], accounts, jobs: [], trash });

test('the page is versioned and lists every provider from the registry, sign-in flows first', () => {
  const vm = accountsViewModel(data([account()], { providers: providers() }), { now });
  assert.equal(vm.version, ACCOUNTS_VIEW_VERSION);
  assert.equal(vm.version, 4);
  assert.deepEqual(
    vm.colA.map((p) => p.id),
    ['claude', 'codex', 'antigravity']
  );
  assert.deepEqual(
    vm.colB.map((p) => p.id),
    ['cursor', 'muse', 'kimi-code', 'qwen', 'zai', 'opencode-go', 'mistral']
  );
  // a provider with no account is still listed, with an empty line and its add action
  const kimi = provider(vm, 'kimi-code');
  assert.equal(kimi.count, 0);
  assert.equal(kimi.countText, '0 accounts');
  assert.equal(kimi.empty, 'No Kimi Code accounts yet.');
  assert.equal(kimi.foot[0].label, 'Add a Kimi Code key');
  assert.equal(kimi.foot[0].enabled, true);
  assert.equal(provider(vm, 'codex').countText, '1 account');
  assert.equal(
    LIVE.add &&
      LIVE.remove &&
      LIVE.signInAgain &&
      LIVE.replaceKey &&
      LIVE.visibilityServer &&
      LIVE.passwordChange &&
      LIVE.devices &&
      LIVE.network,
    true
  );
  assert.equal(LIVE.purgeNow, true);
});

test('rows show the status only for an exception, the last sample and the source', () => {
  const vm = accountsViewModel(
    data([
      account(),
      account({
        id: 'codex:two',
        email: 'two@example.test',
        label: 'two',
        sampledAt: at(-45),
        capabilities: { codexProfile: 'two' },
      }),
      account({
        id: 'codex:three',
        email: 'three@example.test',
        label: 'three',
        status: 'needs_sign_in',
        capabilities: { codexProfile: 'three' },
      }),
      account({
        id: 'codex:four',
        email: 'four@example.test',
        label: 'four',
        sampledAt: null,
        fetchedAt: null,
        capabilities: { codexProfile: 'four' },
      }),
    ]),
    { now }
  );
  assert.equal(row(vm, 'codex:one').status, '');
  assert.equal(row(vm, 'codex:one').sampled, 'sampled 1m ago');
  assert.equal(row(vm, 'codex:two').status, 'Stale');
  assert.equal(row(vm, 'codex:three').status, 'Sign-in needed');
  assert.equal(row(vm, 'codex:four').sampled, 'no reading yet');
  // the name is the heading, the email the line under it, and the plan stays in the meta line
  assert.equal(row(vm, 'codex:one').email, 'one');
  assert.equal(row(vm, 'codex:one').subEmail, 'one@example.test');
  assert.equal(row(vm, 'codex:one').meta, 'Pro');
  assert.equal(row(vm, 'codex:one').src, 'Codex CLI device login');
  assert.equal(row(vm, 'codex:one').srcSub, 'Ubuntu');
});

test('Codex rows: Sign in again and Remove are live from the server; the live login signs in again and refuses Remove inline', () => {
  const accounts = [
    account({ isActive: true }),
    account({
      id: 'codex:two',
      email: 'two@example.test',
      label: 'two',
      capabilities: { codexProfile: 'two' },
    }),
  ];
  const r = registry([
    reg('codex:one', 'codex', { removeRefusal: 'account_active' }),
    reg('codex:two', 'codex'),
  ]);
  const vm = accountsViewModel(data(accounts, { providers: providers() }), { now, registry: r });
  const codex = provider(vm, 'codex');
  assert.equal(codex.slots, 2);
  assert.equal('canSwitch' in codex, false);
  for (const row of codex.rows)
    assert.deepEqual(
      row.actions.map((a) => a.kind),
      ['button', 'icon']
    );
  const active = row(vm, 'codex:one'),
    other = row(vm, 'codex:two');
  assert.equal('active' in active, false);
  assert.equal('activeLabel' in active, false);
  assert.deepEqual(
    other.actions.map((a) => [a.act, a.enabled, a.coming, a.refused]),
    [
      ['signin-again', true, false, false],
      ['remove', true, false, false],
    ]
  );
  // the live login signs in again like any other row (switching was retired, so there is no
  // other account to move to first); only Remove opens its reason under the row
  assert.deepEqual(
    active.actions.map((a) => [a.act, a.value, a.enabled, a.refused]),
    [
      ['signin-again', 'codex:one', true, false],
      ['refuse', 'codex:one\naccount_active', true, true],
    ]
  );
  assert.match(active.actions[0].tip, /live login on Ubuntu is renewed too/);
  assert.doesNotMatch(
    active.actions.map((a) => a.tip).join(' '),
    /another account there first, then sign in again/
  );
  assert.equal(codex.foot[0].act, 'add');
  assert.equal(codex.foot[0].enabled, true);
  assert.equal(codex.foot[0].coming, false);
  // no "coming" anywhere on a live Codex section
  assert.ok(codex.rows.flatMap((x) => x.actions).every((a) => !a.coming));
  // every live control is named for the harness
  assert.equal(other.actions[0].probe, 'signin-again:codex:two');
  assert.equal(other.actions[1].probe, 'remove:codex:two');
});

test('a provider whose sign-in needs a trusted connection says so; one with no flow on the server is "coming"', () => {
  const p = providers({
    codex: {
      signIn: { available: false, unavailableReason: 'secure_transport_required' },
      capabilities: { add: false, signInAgain: false },
    },
    antigravity: {
      signIn: { available: false, unavailableReason: 'not_implemented' },
      capabilities: { add: false, signInAgain: false, remove: false },
    },
  });
  const ag = account({
    id: 'antigravity:one',
    provider: 'antigravity',
    email: 'ag@example.test',
    capabilities: {},
  });
  const vm = accountsViewModel(
    data([account({ id: 'codex:two', capabilities: { codexProfile: 'two' } }), ag], {
      providers: p,
    }),
    {
      now,
      registry: registry([
        reg('codex:two', 'codex'),
        reg('antigravity:one', 'antigravity', { actions: { remove: false } }),
      ]),
    }
  );
  const add = provider(vm, 'codex').foot[0];
  assert.equal(add.enabled, false);
  assert.equal(add.coming, false);
  assert.match(add.tip, /trusted connection/);
  assert.match(row(vm, 'codex:two').actions[0].tip, /local network trust/);
  // Antigravity: Add is coming and the footer reads "Needs setup"
  const agp = provider(vm, 'antigravity');
  assert.equal(agp.foot[0].coming, true);
  assert.equal(agp.needs, true);
  assert.match(agp.how, /^Needs setup: /);
  assert.equal(row(vm, 'antigravity:one').actions.at(-1).coming, true);
  // the reason table behind it
  assert.deepEqual(gate(null, 'add', 'codex').coming, true);
  assert.equal(
    gate(entry('cursor', { accountCount: 1, capabilities: { add: false } }), 'add', 'cursor')
      .reason,
    'Cursor reads one account in this version.'
  );
  assert.equal(
    gate(
      entry('codex', {
        signIn: { available: false, unavailableReason: 'tool_missing' },
        capabilities: { add: false },
      }),
      'add',
      'codex'
    ).reason,
    'The Codex command-line tool is not installed on the dashboard computer.'
  );
});

test("Claude rows open on Mac or Windows; Remove is live, and a computer's default profile is refused with its reason", () => {
  const profiles = [
    { id: 'a', mac: { canOpen: true }, windows: { canOpen: false } },
    {
      id: 'home',
      mac: { canOpen: true, profilePath: '/Users/x/Library/Application Support/Claude' },
      windows: { canOpen: true },
    },
  ];
  const r = registry([
    reg('claude:a', 'claude', { actions: { remove: true } }),
    reg('claude:home', 'claude'),
  ]);
  const vm = accountsViewModel(data([claude('a'), claude('home')], { providers: providers() }), {
    now,
    profiles,
    platform: 'mac',
    registry: r,
  });
  const a = row(vm, 'claude:a');
  assert.deepEqual(
    a.actions.map((x) => [x.act, x.enabled]),
    [
      ['launch', true],
      ['launch', false],
      ['remove', true],
    ]
  );
  assert.equal(a.actions[0].value, 'a:mac');
  assert.equal(a.actions[0].platform, 'apple');
  assert.equal(a.srcSub, 'Mac and Windows');
  assert.equal(LIVE.openClaude, true);
  // the default profile (its folder is the app's own "Claude") is never offered for removal, whatever the server says
  const home = row(vm, 'claude:home');
  assert.deepEqual(
    [home.actions[2].act, home.actions[2].value, home.actions[2].refused],
    ['refuse', 'claude:home\naccount_protected', true]
  );
  assert.match(home.actions[2].tip, /default Claude profile/);
  // and so is a profile the server refuses as protected or default
  const refused = accountsViewModel(data([claude('b')], { providers: providers() }), {
    now,
    registry: registry([reg('claude:b', 'claude', { removeRefusal: 'account_protected' })]),
  });
  assert.equal(row(refused, 'claude:b').actions[2].value, 'claude:b\naccount_protected');
  assert.equal(
    claudeDefaultProfile({ windows: { profilePath: 'C:\\Users\\x\\AppData\\Roaming\\Claude' } }),
    true
  );
  assert.equal(
    claudeDefaultProfile({
      windows: { profilePath: 'C:\\Users\\x\\AppData\\Roaming\\Claude-party' },
    }),
    false
  );
  // both hosts ignore case, so "claude" (and a trailing separator) names the same folder
  assert.equal(
    claudeDefaultProfile({ mac: { profilePath: '/Users/x/Library/Application Support/claude/' } }),
    true
  );
  assert.equal(
    claudeDefaultProfile({ windows: { profilePath: 'C:\\Users\\x\\AppData\\Roaming\\CLAUDE\\' } }),
    true
  );
  assert.equal(claudeDefaultProfile({ mac: { profilePath: '/Users/x/Claude/party' } }), false);
  assert.equal(claudeDefaultProfile({ mac: { isDefault: true } }), true);
  // with Claude Remove off on the server it is "coming", never live
  const off = accountsViewModel(
    data([claude('a')], {
      providers: providers({
        claude: {
          capabilities: { remove: false, add: false },
          signIn: { available: false, unavailableReason: 'not_implemented' },
        },
      }),
    }),
    {
      now,
      profiles,
      registry: registry([reg('claude:a', 'claude', { actions: { remove: false } })]),
    }
  );
  assert.deepEqual(
    [row(off, 'claude:a').actions[2].coming, row(off, 'claude:a').actions[2].enabled],
    [true, false]
  );
  assert.equal(provider(off, 'claude').foot[0].coming, true);
});

test('the Claude trash lists each profile with Restore; Delete now is live with a typed DELETE flow', () => {
  const trash = [
    {
      trashId: 'tr_1',
      provider: 'claude',
      label: 'party@example.test',
      trashedAt: at(-60),
      purgeAfter: '2026-10-31T15:16:00Z',
      state: 'trashed',
    },
    {
      trashId: 'tr_2',
      provider: 'claude',
      label: 'old@example.test',
      trashedAt: at(-60),
      purgeAfter: at(-1),
      state: 'deleting',
    },
  ];
  const vm = accountsViewModel(data([], { providers: providers() }), {
    now,
    registry: registry([], trash),
  });
  const t = provider(vm, 'claude').trash;
  assert.deepEqual(
    t.map((x) => x.id),
    ['tr_1', 'tr_2']
  );
  assert.equal(t[0].sub, 'moved to the trash 1h 0m ago · deleted for good Oct 31');
  assert.deepEqual(
    t[0].actions.map((a) => [a.act, a.enabled, a.coming]),
    [
      ['restore', true, false],
      ['purge', true, false],
    ]
  );
  assert.match(t[0].actions[1].tip, /Type DELETE to confirm/);
  assert.equal(t[1].sub, 'Deleting for good');
  assert.equal(t[1].actions[0].enabled, false);
  assert.deepEqual(
    t[1].actions.map((a) => [a.act, a.enabled, a.coming]),
    [
      ['restore', false, false],
      ['purge', false, false],
    ]
  );
  // a restore under review shows its line
  const asking = accountsViewModel(data([], { providers: providers() }), {
    now,
    registry: registry([], trash),
    lines: {
      'trash:tr_1': {
        kind: 'confirm',
        token: 't',
        effects: ['Its Claude data moves back on Mac and Windows.'],
      },
    },
  });
  const line = provider(asking, 'claude').trash[0].line;
  assert.deepEqual(
    [line.shown, line.kind, line.lead],
    [true, 'confirm', 'Restore party@example.test?']
  );
  assert.deepEqual(
    line.actions.map((a) => a.act),
    ['line-cancel', 'restore-commit']
  );
  assert.equal(provider(vm, 'codex').trash.length, 0);
});

test('Central Logins step 3: the Accounts view carries only the server flag', () => {
  const vm = accountsViewModel(data([account()], { providers: providers(), loginsStep3: true }), { now });
  assert.equal(vm.loginsStep3, true);
  const off = accountsViewModel(data([account()], { providers: providers(), loginsStep3: false }), { now });
  assert.equal(off.loginsStep3, false);
  const missing = accountsViewModel(data([account()], { providers: providers() }), { now });
  assert.equal(missing.loginsStep3, false);
});

test('Central Logins step 3 on: a Codex row signs in through T3 and offers no device sign-in to save', () => {
  const accounts = [account({ isActive: true }), account({ id: 'codex:two', email: 'two@example.test', label: 'two' })];
  const r = registry([
    reg('codex:one', 'codex', { removeRefusal: 'account_active' }),
    reg('codex:two', 'codex'),
  ]);
  const vm = accountsViewModel(data(accounts, { providers: providers(), loginsStep3: true }), { now, registry: r });
  // the plain row: the T3 note takes the device sign-in's place and Remove stays
  const plain = row(vm, 'codex:two');
  assert.deepEqual(plain.actions.map((a) => a.kind), ['quiet', 'icon']);
  assert.equal(plain.actions[0].label, 'Signs in through T3 on this computer');
  assert.equal(plain.actions[0].enabled, false);
  assert.equal(plain.actions.some((a) => a.act === 'signin-again'), false);
  // a refused row loses it too: nothing is saved that the T3 sign-in would never read or renew
  const refused = row(vm, 'codex:one');
  assert.deepEqual(refused.actions.map((a) => [a.act, a.kind]), [['', 'quiet'], ['refuse', 'icon']]);
  // step 3 off: the same rows keep AAC's own device-code sign-in
  const off = accountsViewModel(data(accounts, { providers: providers() }), { now, registry: r });
  assert.deepEqual(row(off, 'codex:two').actions.map((a) => a.act), ['signin-again', 'remove']);
  assert.deepEqual(row(off, 'codex:one').actions.map((a) => a.act), ['signin-again', 'refuse']);
});

test('Antigravity: an account row has Sign in again and Remove, and no switch slot or policy', () => {
  const ag = account({
    id: 'antigravity:one',
    provider: 'antigravity',
    email: 'ag@example.test',
    label: 'Antigravity one',
    plan: 'Google AI Pro',
    capabilities: {},
  });
  const vm = accountsViewModel(data([ag]), { now });
  const r = row(vm, 'antigravity:one');
  assert.deepEqual(
    r.actions.map((a) => a.act || a.kind),
    ['signin-again', 'remove']
  );
  // an existing account signs in again; only the first sign-in says "Sign in"
  assert.equal(r.actions[0].label, 'Sign in again');
  assert.equal('ag' in provider(vm, 'antigravity'), false);
  assert.equal('ag' in vm, false);
  assert.equal('policies' in vm, false);
});

test('Antigravity: Add, Sign in and Remove are served through the terminal fallback, never coming', () => {
  const ag1 = account({
    id: 'antigravity:profile:gmail',
    provider: 'antigravity',
    email: 'gmail@example.test',
    capabilities: { antigravityProfileId: 'gmail' },
  });
  const ag2 = account({
    id: 'antigravity:profile:party',
    provider: 'antigravity',
    email: 'party@example.test',
    capabilities: { antigravityProfileId: 'party' },
  });
  const p = providers({
    antigravity: {
      signIn: { available: false, unavailableReason: 'preflight_failed' },
      capabilities: { add: false, signInAgain: false, remove: true },
    },
  });
  const r = registry([
    reg('antigravity:profile:gmail', 'antigravity', {
      actions: { signInAgain: true, remove: true },
    }),
    reg('antigravity:profile:party', 'antigravity', {
      actions: { signInAgain: true, remove: true },
    }),
  ]);
  const vm = accountsViewModel(data([ag1, ag2], { providers: p }), { now, registry: r });
  const section = provider(vm, 'antigravity');
  // Add is off with the terminal command, never coming; the footer reads Needs setup
  assert.equal(section.foot[0].coming, false);
  assert.equal(section.foot[0].enabled, false);
  assert.match(section.foot[0].tip, /terminal on Ubuntu/);
  assert.match(section.how, /^Needs setup: /);
  for (const id of ['antigravity:profile:gmail', 'antigravity:profile:party']) {
    const actions = row(vm, id).actions;
    assert.deepEqual(
      actions.map((a) => [a.act || a.kind, a.enabled, a.coming]),
      [
        ['signin-again', true, false],
        ['remove', true, false],
      ]
    );
    assert.match(actions[0].tip, /terminal on Ubuntu/);
    // saved profiles sign in again, like every other existing signed-in account
    assert.equal(actions[0].label, 'Sign in again');
  }
});

test('Antigravity: Add is live and the section explains the supervised login when the dashboard host can run it', () => {
  const ag1 = account({
    id: 'antigravity:profile:gmail',
    provider: 'antigravity',
    email: 'gmail@example.test',
    capabilities: { antigravityProfileId: 'gmail' },
  });
  const p = providers({
    antigravity: {
      signIn: { available: true, unavailableReason: null },
      capabilities: { add: true, signInAgain: true, remove: true },
    },
  });
  const r = registry([
    reg('antigravity:profile:gmail', 'antigravity', {
      actions: { signInAgain: true, remove: true },
    }),
  ]);
  const vm = accountsViewModel(data([ag1], { providers: p }), { now, registry: r });
  const section = provider(vm, 'antigravity');
  // T7: the section no longer reads "Needs setup", and Add is enabled
  assert.equal(section.needs, false);
  assert.equal(section.how, 'The dashboard host runs and supervises the CLI login.');
  assert.deepEqual(
    [section.foot[0].act, section.foot[0].enabled, section.foot[0].coming],
    ['add', true, false]
  );
  assert.match(section.foot[0].tip, /under supervision/);
  // the saved profile signs in again through the same supervised job
  assert.deepEqual(
    row(vm, 'antigravity:profile:gmail').actions.map((a) => [a.act || a.kind, a.enabled, a.coming]),
    [
      ['signin-again', true, false],
      ['remove', true, false],
    ]
  );
});

test('Antigravity: the live login signs in again (enabled), only Remove is refused, and the terminal flow shows the command', () => {
  const ag1 = account({
    id: 'antigravity:profile:gmail',
    provider: 'antigravity',
    email: 'gmail@example.test',
    capabilities: { antigravityProfileId: 'gmail' },
  });
  const p = providers({
    antigravity: {
      signIn: { available: false, unavailableReason: 'preflight_failed' },
      capabilities: { add: false, signInAgain: false, remove: true },
    },
  });
  // The server lists Sign in again for the live login (switching is gone); Remove keeps account_active.
  const r = registry([
    reg('antigravity:profile:gmail', 'antigravity', {
      actions: { signInAgain: true, remove: true },
      removeRefusal: 'account_active',
    }),
  ]);
  const vm = accountsViewModel(data([ag1], { providers: p }), { now, registry: r });
  const actions = row(vm, 'antigravity:profile:gmail').actions;
  assert.deepEqual(
    actions.map((a) => [a.act, a.value, a.enabled, a.refused, a.label]),
    [
      ['signin-again', 'antigravity:profile:gmail', true, false, 'Sign in again'],
      ['refuse', 'antigravity:profile:gmail\naccount_active', true, true, 'Remove'],
    ]
  );
  assert.equal(actions[0].probe, 'signin-again:antigravity:profile:gmail');
  assert.match(actions[0].tip, /live Antigravity login there is renewed too/);
  assert.doesNotMatch(actions.map((a) => a.tip).join(' '), /another (account|profile)[^.]*first/i);
  // the terminal flow: title, command in the body, Copy + Close
  const view = flowView('antigravity', { type: 'terminal', step: 'run', provider: 'antigravity', accountId: ag1.id, email: ag1.email, command: 'ai-account-center antigravity signin gmail' });
  assert.equal(view.open, true);
  assert.match(view.title, /gmail@example.test/);
  assert.match(view.body, /ai-account-center antigravity signin gmail/);
  assert.deepEqual(view.actions.map(a => a.act), ['flow-copy', 'flow-cancel']);
  // FW2-B: the panel watches for the import, and says so while it does
  assert.equal(view.waiting, 'Waiting for the terminal sign-in to finish');
  const expired = flowView('antigravity', { type: 'terminal', step: 'run', provider: 'antigravity', accountId: ag1.id, email: ag1.email, command: 'ai-account-center antigravity signin gmail', terminalExpired: true });
  assert.equal(expired.waiting, '');
  assert.match(expired.body, /watch has lapsed/);
});

// Deep review 2026-11-26 (Medium): the dashboard and the inventory arrive before the registry. A login that just
// became live (the inventory's selected profile bound to this row) keeps the renewal tip while the registry still
// has its old reply (no refusal yet); the registry still decides whether Sign in again is enabled.
test('Antigravity: a newly live login keeps its renewal tip while the registry catches up', () => {
  const ag1 = account({
    id: 'antigravity:profile:gmail', provider: 'antigravity', email: 'gmail@example.test', platform: 'ubuntu',
    capabilities: { antigravityProfileId: 'gmail' },
  });
  const inventory = (selected) => ({ schemaVersion: 1, hostId: 'ubuntu', profiles: [
    { id: 'gmail', email: 'gmail@example.test', hostId: 'ubuntu', available: true, selected },
  ] });
  const p = providers({ antigravity: { capabilities: { add: false, signInAgain: true, remove: true } } });
  const stale = registry([reg('antigravity:profile:gmail', 'antigravity', { actions: { signInAgain: true, remove: true }, removeRefusal: null })]);
  const tip = (ctx) => row(accountsViewModel(data([ag1], { providers: p }), { now, ...ctx }), 'antigravity:profile:gmail').actions[0];
  assert.match(tip({ registry: stale, antigravityInventory: inventory(true) }).tip, /live Antigravity login there is renewed too/);
  assert.match(tip({ registry: stale, antigravityInventory: inventory(false) }).tip, /Sign in from a terminal on Ubuntu/);
  assert.match(tip({ registry: stale }).tip, /Sign in from a terminal on Ubuntu/);
  // the registry gates the action: a refused sign-in stays off, live or not
  const off = registry([reg('antigravity:profile:gmail', 'antigravity', { actions: { signInAgain: false, remove: true }, removeRefusal: null })]);
  assert.equal(tip({ registry: off, antigravityInventory: inventory(true) }).enabled, false);
  assert.equal(tip({ antigravityInventory: inventory(true) }).enabled, false);
});

test('an account whose readings come from Nas1 says so, while its platform stays ubuntu', () => {
  const accounts = [
    account({ id: 'zai:acct:nas', provider: 'zai', email: null, label: 'Nas', platform: 'ubuntu', host: 'nas1', capabilities: {} }),
    account({ id: 'kimi-code:acct:nas', provider: 'kimi-code', email: 'k@example.test', label: 'Kimi', platform: 'ubuntu', host: 'nas1', capabilities: {} }),
  ];
  const r = registry([
    reg('zai:acct:nas', 'zai', { credential: { kind: 'aac-key', last4: 'n4s1', fingerprint: 'sha256:0' }, actions: { replaceKey: true } }),
    reg('kimi-code:acct:nas', 'kimi-code', { credential: { kind: 'discover' }, actions: { recheck: true } }),
  ]);
  const vm = accountsViewModel(data(accounts, { providers: providers() }), { now, registry: r });
  assert.equal(row(vm, 'zai:acct:nas').srcSub, 'stored on Nas1');
  assert.equal(row(vm, 'kimi-code:acct:nas').srcSub, 'Nas1');
});

test('API-key, browser and app providers: keys show their last 4, Replace key and Remove are live, sessions sign in and re-check', () => {
  const accounts = [
    account({
      id: 'zai:acct:9f2c41d0',
      provider: 'zai',
      email: null,
      label: 'Work',
      capabilities: {},
    }),
    account({
      id: 'opencode-go:usage',
      provider: 'opencode-go',
      email: 'k@example.test',
      label: 'OpenCode',
      windows: [
        { key: 'console-fiveHour', label: '5 hours', kind: 'rate_limit', usedPercent: 20, remainingPercent: 80, resetAt: at(120), windowMinutes: 300 },
        { key: 'zen-balance', label: 'Wallet', kind: 'balance', remaining: 8.25, unit: 'USD' },
      ],
      capabilities: {},
    }),
    account({
      id: 'qwen:usage',
      provider: 'qwen',
      email: 'q@example.test',
      label: 'Qwen',
      platform: 'windows',
      capabilities: {},
    }),
    account({
      id: 'cursor:usage',
      provider: 'cursor',
      email: 'c@example.test',
      label: 'Cursor',
      platform: 'mac',
      capabilities: {},
    }),
  ];
  const r = registry([
    reg('zai:acct:9f2c41d0', 'zai', {
      credential: { kind: 'aac-key', last4: 'x7Qa', fingerprint: 'sha256:0', storedOn: 'ubuntu' },
      actions: { replaceKey: true, signInAgain: false },
    }),
    reg('opencode-go:usage', 'opencode-go', {
      credential: { kind: 'discover' },
      actions: { replaceKey: false, signInAgain: false, recheck: true },
    }),
    reg('qwen:usage', 'qwen', { credential: { kind: 'discover' }, actions: { recheck: true } }),
    reg('cursor:usage', 'cursor', {
      credential: { kind: 'discover' },
      actions: { recheck: true, open: ['mac'] },
    }),
  ]);
  const vm = accountsViewModel(
    data(accounts, {
      providers: providers({
        muse: {
          signIn: { available: false, unavailableReason: 'not_implemented' },
          capabilities: { signInAgain: false, add: false },
        },
      }),
    }),
    { now, registry: r }
  );
  const zai = row(vm, 'zai:acct:9f2c41d0');
  assert.equal(zai.src, 'API key ending x7Qa');
  assert.equal(zai.srcSub, 'stored on Ubuntu');
  assert.deepEqual(
    zai.actions.map((a) => [a.act, a.enabled]),
    [
      ['replace-key', true],
      ['remove', true],
    ]
  );
  // the discover entry stands for the stored keys no account names (N2): Re-check with Remove.
  // Its wallet controls are per-row too: this fixture advertises no webSession
  // capability, so the row carries no wallet actions.
  const found = row(vm, 'opencode-go:usage');
  assert.equal(found.src, 'Stored keys no account names');
  assert.deepEqual(
    found.actions.map((a) => [a.act, a.label, a.enabled]),
    [
      ['recheck', 'Re-check', true],
      ['remove', 'Remove', true],
    ]
  );
  // Qwen is a browser session, never an API key (CONTRACT-registry-lifecycle 7)
  assert.equal(provider(vm, 'qwen').kindLabel, 'Console session by browser extension');
  assert.deepEqual(
    row(vm, 'qwen:usage').actions.map((a) => [a.act, a.label, a.enabled]),
    [
      ['signin', 'Sign in again', true],
      ['remove', 'Remove', true],
    ]
  );
  assert.deepEqual(
    provider(vm, 'qwen').foot.map((a) => [a.act, a.enabled]),
    [
      ['session-signin', true],
      ['recheck', true],
    ]
  );
  assert.deepEqual(
    row(vm, 'cursor:usage').actions.map((a) => [a.kind, a.act || a.label]),
    [
      ['quiet', 'Session from the app'],
      ['icon', 'remove'],
    ]
  );
  assert.deepEqual(
    provider(vm, 'cursor').foot.map((a) => [a.act, a.value, a.enabled]),
    [
      ['session-signin', 'cursor', true],
      ['recheck', 'cursor:usage', true],
    ]
  );
  assert.match(provider(vm, 'cursor').foot[0].tip, /any computer the dashboard reads/);
  // Muse's sign-in is not on the server: "coming" with its reason; Re-check needs an account first
  const muse = provider(vm, 'muse');
  assert.deepEqual(
    muse.foot.map((a) => [a.act, a.coming]),
    [
      ['session-signin', true],
      ['recheck', false],
    ]
  );
  assert.match(muse.foot[1].tip, /Sign in first/);
  assert.equal(muse.kindLabel, 'Device-code sign-in');
  assert.deepEqual(
    provider(vm, 'opencode-go').foot.map((a) => a.label),
    ['Add another OpenCode Go key']
  );
});

test('Muse Sign in is live with a device code on the Mac once the server offers it', () => {
  const now = Date.now();
  const museAccount = account({
    id: 'muse:usage',
    provider: 'muse',
    email: 'muse-user@example.test',
    platform: 'mac',
  });
  const r = registry([
    reg('muse:usage', 'muse', {
      credential: { kind: 'discover' },
      actions: { signInAgain: true, remove: false, recheck: true },
    }),
  ]);
  const vm = accountsViewModel(
    data([museAccount], {
      providers: providers({
        muse: {
          signIn: { available: true, unavailableReason: null },
          capabilities: { signInAgain: true, add: false },
        },
      }),
    }),
    { now, registry: r }
  );
  const muse = provider(vm, 'muse');
  assert.equal(muse.how, 'Device-code sign-in on the Mac; then Sync in the Brave extension for quota.');
  assert.deepEqual(
    muse.foot.map((a) => [a.act, a.enabled, a.coming]),
    [
      ['session-signin', true, false],
      ['recheck', true, false],
    ]
  );
  assert.match(muse.foot[0].tip, /device-code sign-in on the Mac.*Sync in the Brave extension/);
});

test('"Show on dashboard" and "Show in tray" are saved on the server; the tray toggle waits for its route', () => {
  const kimi = account({
    id: 'kimi-code:usage',
    provider: 'kimi-code',
    email: 'k@example.test',
    capabilities: {},
  });
  const hidden = accountsViewModel(
    data([kimi], {
      providers: providers(),
      settings: {
        refreshIntervalSeconds: 60,
        hiddenProviders: ['kimi-code'],
        hiddenAccountIds: [],
        visibilityAvailable: true,
      },
    }),
    { now }
  );
  const k = provider(hidden, 'kimi-code');
  assert.equal(k.visible, false);
  assert.equal(k.hiddenNote, 'Hidden on the dashboard');
  assert.equal(k.rows.length, 1);
  assert.equal(k.toggleEnabled, true);
  assert.match(k.toggleTip, /every browser/);
  // without settings.trayHiddenProviders the server has no tray route yet
  assert.deepEqual([k.trayVisible, k.trayEnabled, k.trayComing], [true, false, true]);
  const tray = accountsViewModel(
    data([kimi], {
      providers: providers(),
      settings: { hiddenProviders: [], hiddenAccountIds: [], trayHiddenProviders: ['kimi-code'] },
    }),
    { now }
  );
  assert.deepEqual(
    [
      provider(tray, 'kimi-code').trayVisible,
      provider(tray, 'kimi-code').trayEnabled,
      provider(tray, 'kimi-code').trayComing,
      provider(tray, 'kimi-code').visible,
    ],
    [false, true, false, true]
  );
  // a save waiting or in flight holds the toggles of its kind only, whatever else is busy
  const waiting = accountsViewModel(
    data([kimi], {
      providers: providers(),
      settings: { hiddenProviders: [], hiddenAccountIds: [], trayHiddenProviders: [] },
    }),
    { now, visPending: ['show:zai'], busyAct: '' }
  );
  assert.deepEqual(
    [provider(waiting, 'kimi-code').toggleEnabled, provider(waiting, 'kimi-code').trayEnabled],
    [false, true]
  );
  const trayWaiting = accountsViewModel(
    data([kimi], {
      providers: providers(),
      settings: { hiddenProviders: [], hiddenAccountIds: [], trayHiddenProviders: [] },
    }),
    { now, visPending: ['tray:zai'], busyAct: 'recheck:zai:usage' }
  );
  assert.deepEqual(
    [
      provider(trayWaiting, 'kimi-code').toggleEnabled,
      provider(trayWaiting, 'kimi-code').trayEnabled,
    ],
    [true, false]
  );
  // an unreadable visibility file keeps the toggles from saving over it
  const broken = accountsViewModel(
    data([kimi], { settings: { hiddenProviders: [], visibilityAvailable: false } }),
    { now }
  );
  assert.equal(provider(broken, 'kimi-code').toggleEnabled, false);
  // a hidden Codex keeps its row actions on this page
  const codex = accountsViewModel(
    data(
      [
        account({ isActive: true }),
        account({
          id: 'codex:two',
          email: 'two@example.test',
          capabilities: { codexProfile: 'two' },
        }),
      ],
      { settings: { hiddenProviders: ['codex'] } }
    ),
    { now }
  );
  assert.deepEqual(
    row(codex, 'codex:two').actions.map((a) => a.act || a.kind),
    ['signin-again', 'remove']
  );
});

test('Update apps results are grouped by computer, never invented', () => {
  assert.equal(updateResultsView(null, now).shown, false);
  assert.deepEqual(
    updateResultsView(null, now)
      .headRuns.map((r) => r.text)
      .join(''),
    'No run yet. Update apps in the header runs one.'
  );
  const result = (platform, appLabel, status, extra = {}) => ({
    appId: appLabel.toLowerCase().replace(/ /g, '-'),
    appLabel,
    platform,
    status,
    previousVersion: null,
    version: null,
    message: 'Done',
    ...extra,
  });
  const done = updateResultsView(
    {
      state: 'failed',
      startedAt: at(-30),
      finishedAt: at(-20),
      activePlatform: null,
      results: [
        result('ubuntu', 'Codex CLI', 'updated', { previousVersion: '1.0.0', version: '1.1.0' }),
        result('mac', 'Claude Desktop', 'current'),
        result('mac', 'Muse Code', 'failed'),
      ],
    },
    now
  );
  assert.equal(done.headRuns.map((r) => r.text).join(''), 'Last run 20m ago · 3 results, 1 updated, 1 current, 1 failed');
  assert.deepEqual(
    done.hosts.map((h) => h.id),
    ['mac', 'windows', 'ubuntu', 'nas1', 'alexis', 'odroid', '1070ti']
  );
  // Nas1 is a second Ubuntu computer: its own row, labelled Nas1, with the Ubuntu glyph.
  assert.deepEqual([done.hosts[3].label, done.hosts[3].platform], ['Nas1', 'ubuntu']);
  assert.deepEqual(
    done.hosts[3].items.map((i) => i.app),
    ['No results from this computer']
  );
  assert.deepEqual(
    done.hosts[0].items.map((i) => [i.app, i.result, i.tone]),
    [
      ['Claude Desktop', 'Already current', ''],
      ['Muse Code', 'Failed', 'crit'],
    ]
  );
  assert.deepEqual(
    done.hosts[1].items.map((i) => i.app),
    ['No results from this computer']
  );
  assert.equal(done.hosts[2].items[0].result, 'Updated to 1.1.0');
  assert.match(done.hosts[2].items[0].tip, /1\.0\.0 to 1\.1\.0/);
  const running = updateResultsView(
    {
      state: 'running',
      startedAt: at(-1),
      finishedAt: null,
      activePlatform: 'mac',
      results: [result('ubuntu', 'Codex CLI', 'current')],
    },
    now
  );
  // A job that names no expectedResults counts 12 apps on each of the 7 computers.
  assert.equal(running.headRuns.map((r) => r.text).join(''), 'Running now · 1 of 84 done');
  assert.deepEqual(
    running.hosts.map((h) => h.items.map((i) => i.result)),
    [['Running'], [''], ['Already current'], [''], [''], [''], ['']]
  );
  assert.equal(running.hosts[0].items[0].running, true);
  assert.equal(running.hosts[1].items[0].app, 'Waiting for its turn');
});

test('Update apps offers Retry failed only for failed or unknown rows of a finished run', () => {
  const result = (platform, appLabel, status, extra = {}) => ({
    appId: appLabel.toLowerCase().replace(/ /g, '-'),
    appLabel,
    platform,
    status,
    previousVersion: null,
    version: null,
    message: 'Done',
    ...extra,
  });
  const job = (results, state = 'failed') => ({
    state,
    startedAt: at(-30),
    finishedAt: state === 'running' ? null : at(-20),
    activePlatform: null,
    results,
  });
  assert.equal(updateResultsView(null, now).retry, false);
  for (const status of ['failed', 'restart_failed', 'unknown']) {
    assert.equal(
      updateResultsView(job([result('ubuntu', 'ZCode', 'failed', { status })]), now).retry,
      true,
      status
    );
  }
  for (const status of ['updated', 'current', 'not_installed', 'skipped', 'action_required', 'held']) {
    assert.equal(
      updateResultsView(job([result('ubuntu', 'ZCode', status)]), now).retry,
      false,
      status
    );
  }
  assert.equal(
    updateResultsView(
      job([result('ubuntu', 'ZCode', 'failed')], 'running'),
      now
    ).retry,
    false,
    'a running job has no Retry failed action'
  );
  // A retry job's panel lists only the computers it reruns.
  const scoped = updateResultsView(
    {
      state: 'completed',
      startedAt: at(-30),
      finishedAt: at(-20),
      activePlatform: null,
      expectedResults: 2,
      scope: { ubuntu: ['antigravity-cli', 'zcode'] },
      results: [
        result('ubuntu', 'Antigravity CLI', 'updated', { version: '1.5.9' }),
        result('ubuntu', 'ZCode', 'updated', { version: '0.65.1' }),
      ],
    },
    now
  );
  assert.deepEqual(scoped.hosts.map((h) => h.id), ['ubuntu']);
  assert.equal(scoped.retry, false);
  assert.equal(
    scoped.headRuns.map((r) => r.text).join(''),
    'Last run 20m ago · 2 results, 2 updated'
  );
});

test('Update apps Muse catalog-pending row reads as a failure, updated or not', () => {
  const catalogMessage =
    'The new models are not registered yet. Open Muse once on this computer, then run Update apps again.';
  const job = {
    state: 'failed',
    startedAt: at(-30),
    finishedAt: at(-20),
    activePlatform: null,
    results: [
      {
        appId: 'muse-code', appLabel: 'Muse Code', platform: 'ubuntu', status: 'restart_failed',
        previousVersion: '1.2.3', version: '1.2.4', message: catalogMessage,
      },
      {
        appId: 'muse-code', appLabel: 'Muse Code', platform: 'mac', status: 'failed',
        previousVersion: '1.2.3', version: '1.2.3', message: catalogMessage,
      },
      {
        appId: 'codex-cli', appLabel: 'Codex CLI', platform: 'ubuntu', status: 'updated',
        previousVersion: '1.0.0', version: '1.1.0', message: 'Updated and restarted running instances.',
      },
    ],
  };
  const view = updateResultsView(job, now);
  const museMoved = view.hosts.find((h) => h.id === 'ubuntu').items.find((i) => i.app === 'Muse Code');
  // deep review 2026-11-26 (High): a failed model refresh reads as a failure, and the moved binary says it updated
  assert.deepEqual([museMoved.result, museMoved.tone], ['Updated, model refresh failed', 'crit']);
  assert.match(museMoved.tip, /not registered yet/);
  assert.match(museMoved.tip, /Open Muse once/);
  assert.match(museMoved.tip, /1\.2\.3 to 1\.2\.4/);
  // the stale-catalog row that never moved: honest, and never "Updated"
  const museStale = view.hosts.find((h) => h.id === 'mac').items.find((i) => i.app === 'Muse Code');
  assert.deepEqual([museStale.result, museStale.tone], ['Model refresh failed', 'crit']);
  assert.match(museStale.tip, /not registered yet/);
  // a clean updated row keeps its version label and good tone
  const codex = view.hosts.find((h) => h.id === 'ubuntu').items.find((i) => i.app === 'Codex CLI');
  assert.deepEqual([codex.result, codex.tone], ['Updated to 1.1.0', 'good']);
  // the headline names the pending catalogs alongside the failure count
  assert.match(view.headRuns.map((r) => r.text).join(''), /2 failed, 2 models not yet registered/);
});

test('Update apps cancel and readiness states read as plain text', () => {
  const result = (platform, appLabel, status, extra = {}) => ({
    appId: appLabel.toLowerCase().replace(/ /g, '-'),
    appLabel,
    platform,
    status,
    previousVersion: null,
    version: null,
    message: 'Done',
    ...extra,
  });
  const cancelling = updateResultsView(
    {
      state: 'running',
      startedAt: at(-1),
      finishedAt: null,
      activePlatform: 'mac',
      cancelRequested: true,
      expectedResults: 21,
      results: [result('ubuntu', 'Codex CLI', 'current')],
    },
    now
  );
  assert.equal(cancelling.cancelling, true);
  assert.equal(cancelling.headRuns.map((r) => r.text).join(''), 'Cancelling… · 1 of 21 done');
  const idle = updateResultsView(
    {
      state: 'running',
      startedAt: at(-1),
      finishedAt: null,
      activePlatform: 'mac',
      results: [result('ubuntu', 'Codex CLI', 'current')],
    },
    now
  );
  assert.equal(idle.cancelling, false);
  const done = updateResultsView(
    {
      state: 'completed',
      startedAt: at(-30),
      finishedAt: at(-20),
      activePlatform: null,
      cancelRequested: true,
      results: [
        result('ubuntu', 'Codex CLI', 'current'),
        result('mac', 'Muse Code', 'skipped', { message: 'Skipped: cancelled' }),
        result('windows', 'OMP', 'unknown', {
          message: 'Unknown: this computer is not reachable.',
        }),
        result('windows', 'Claude Code', 'unknown', {
          message: 'Unknown: the readiness check could not run.',
        }),
      ],
    },
    now
  );
  assert.equal(
    done.headRuns.map((r) => r.text).join(''),
    'Last run 20m ago · 4 results, 1 current, 1 skipped, 2 unknown, cancelled'
  );
  assert.deepEqual(
    done.hosts[0].items.map((i) => i.result),
    ['Skipped: cancelled']
  );
  assert.deepEqual(
    done.hosts[1].items.map((i) => i.result),
    ['Unknown: Windows not reachable', 'Unknown']
  );
  assert.equal(done.hosts[1].items[0].tip, 'Unknown: this computer is not reachable.');
});

test('A held Antigravity update reads as a warning that names the build waiting for review', () => {
  const row = (platform, extra = {}) => ({
    appId: 'antigravity-cli',
    appLabel: 'Antigravity CLI',
    platform,
    status: 'held',
    previousVersion: '1.2.16',
    version: '1.2.16',
    message:
      'Update held: the newest Antigravity version is waiting for a switching review; the reviewed version stays installed.',
    ...extra,
  });
  const done = updateResultsView(
    {
      state: 'completed',
      startedAt: at(-30),
      finishedAt: at(-20),
      activePlatform: null,
      results: [
        row('mac', { heldVersion: '1.3.0' }),
        row('windows', { heldVersion: '1.3.0; id' }),
        row('ubuntu', {
          message:
            'Update held: the newest Antigravity version could not be checked against the switching review, so nothing was installed.',
        }),
        row('nas1', { heldVersion: '1.3.0' }),
      ],
    },
    now
  );
  assert.equal(done.headRuns.map((r) => r.text).join(''), 'Last run 20m ago · 4 results, 4 held');
  assert.deepEqual(
    done.hosts.map((host) => host.items.map((i) => [i.app, i.result, i.tone])),
    [
      [['Antigravity CLI', 'Update held', 'warn']],
      [['Antigravity CLI', 'Update held', 'warn']],
      [['Antigravity CLI', 'Update held', 'warn']],
      [['Antigravity CLI', 'Update held', 'warn']],
      [['No results from this computer', '', '']],
      [['No results from this computer', '', '']],
      [['No results from this computer', '', '']],
    ]
  );
  assert.equal(
    done.hosts[0].items[0].tip,
    'Update held: Antigravity 1.3.0 is waiting for a review; 1.2.16 stays installed.'
  );
  // A held version that is not a plain version falls back to the fixed message.
  assert.match(done.hosts[1].items[0].tip, /^Update held: the newest Antigravity version is waiting/);
  assert.match(done.hosts[2].items[0].tip, /could not be checked/);
});

test('Update apps action-required rows read as needs-action warnings, never failures', () => {
  const result = (platform, appLabel, status, extra = {}) => ({
    appId: appLabel.toLowerCase().replace(/ /g, '-'),
    appLabel,
    platform,
    status,
    previousVersion: null,
    version: null,
    message: 'Done',
    ...extra,
  });
  const done = updateResultsView(
    {
      state: 'completed',
      startedAt: at(-30),
      finishedAt: at(-20),
      activePlatform: null,
      results: [
        result('mac', 'Codex Desktop', 'action_required', {
          message: 'Quit the app, then run Update apps again.',
        }),
        result('windows', 'Claude Desktop', 'action_required', {
          message: 'The download was blocked; open the app to check for updates.',
        }),
      ],
    },
    now
  );
  assert.equal(
    done.headRuns.map((r) => r.text).join(''),
    'Last run 20m ago · 2 results, 2 need action'
  );
  assert.deepEqual(
    done.hosts[0].items.map((i) => [i.app, i.result, i.tone]),
    [['Codex Desktop', 'Quit to finish update', 'warn']]
  );
  assert.equal(
    done.hosts[0].items[0].tip,
    'Quit the app, then run Update apps again.'
  );
  assert.deepEqual(
    done.hosts[1].items.map((i) => [i.app, i.result, i.tone]),
    [['Claude Desktop', 'Update it in the app', 'warn']]
  );
});

test('Update apps shows a desktop download live with how long it has run', () => {
  const view = (phase, seconds) => updateResultsView(
    {
      state: 'running',
      startedAt: at(-6),
      finishedAt: null,
      activePlatform: 'windows',
      hosts: {
        ubuntu: { state: 'done', currentApp: null, phase: null },
        mac: { state: 'done', currentApp: null, phase: null },
        windows: { state: 'running', currentApp: 'codex-desktop', phase, phaseSince: new Date(now - seconds * 1000).toISOString() },
      },
      expectedResults: 21,
      results: [],
    },
    now
  ).hosts.find((h) => h.id === 'windows').items[0];
  const downloading = view('downloading', 65);
  assert.equal(downloading.app, 'Codex Desktop');
  assert.equal(downloading.result, 'Downloading · 1m 05s');
  assert.equal(downloading.tip, 'Windows is downloading the new Codex Desktop now (1m 05s so far)');
  assert.equal(view('downloading', 4).result, 'Downloading · 4s');
  // Short checks and updates stay calm; a long one shows its time too.
  assert.equal(view('updating', 3).result, 'Updating');
  assert.equal(view('updating', 42).result, 'Updating · 42s');
  // A job saved before phase times existed shows the plain word.
  const legacy = updateResultsView({
    state: 'running', startedAt: at(-1), finishedAt: null, activePlatform: 'windows', expectedResults: 21, results: [],
    hosts: { ubuntu: { state: 'done', currentApp: null, phase: null }, mac: { state: 'done', currentApp: null, phase: null },
      windows: { state: 'running', currentApp: 'codex-desktop', phase: 'downloading' } },
  }, now).hosts.find((h) => h.id === 'windows').items[0];
  assert.equal(legacy.result, 'Downloading');
});

test('Update apps elapsed text ticks in whole 15-second steps so status polls dedup', () => {
  const job = {
    state: 'running',
    startedAt: at(-6),
    finishedAt: null,
    activePlatform: 'windows',
    hosts: {
      ubuntu: { state: 'done', currentApp: null, phase: null },
      mac: { state: 'done', currentApp: null, phase: null },
      windows: { state: 'running', currentApp: 'codex-desktop', phase: 'downloading', phaseSince: new Date(now - 60_000).toISOString() },
    },
    expectedResults: 21,
    results: [],
  };
  // Two polls inside one 15-second tick push byte-identical view models, so
  // bridge.js pushModel skips the Slint rebuild that made scrolling choppy.
  const first = updateResultsView(job, now + 3_000);
  const second = updateResultsView(job, now + 12_000);
  assert.equal(JSON.stringify(first), JSON.stringify(second));
  const nextTick = updateResultsView(job, now + 15_000);
  assert.notEqual(JSON.stringify(first), JSON.stringify(nextTick));
});

test('Update apps reads a named quit-first row as the same needs-action warning', () => {
  const view = updateResultsView({
    state: 'completed', startedAt: at(-6), finishedAt: at(-1), activePlatform: null, expectedResults: 21,
    hosts: null,
    results: [{ appId: 'codex-desktop', appLabel: 'Codex Desktop', platform: 'windows', status: 'action_required',
      previousVersion: '26.930.3748.0', version: '26.930.3748.0',
      message: 'Quit Codex Desktop to finish its update, then run Update apps again.' }],
  }, now);
  const row = view.hosts.find((h) => h.id === 'windows').items[0];
  assert.deepEqual([row.app, row.result, row.tone], ['Codex Desktop', 'Quit to finish update', 'warn']);
});

test('Update apps shows every computer working at once, each on its own app', () => {
  const result = (platform, appLabel, status, extra = {}) => ({
    appId: appLabel.toLowerCase().replace(/ /g, '-'),
    appLabel,
    platform,
    status,
    previousVersion: null,
    version: null,
    message: 'Done',
    ...extra,
  });
  const running = updateResultsView(
    {
      state: 'running',
      startedAt: at(-1),
      finishedAt: null,
      activePlatform: 'ubuntu',
      hosts: {
        ubuntu: { state: 'running', currentApp: 'codex-cli', phase: 'updating' },
        mac: { state: 'running', currentApp: null, phase: 'checking' },
        windows: { state: 'done', currentApp: null, phase: null },
        nas1: { state: 'running', currentApp: 'claude-code', phase: 'checking' },
      },
      expectedResults: 32,
      results: [
        result('ubuntu', 'OMP', 'current'),
        result('windows', 'Codex CLI', 'updated', { previousVersion: '1.0.0', version: '1.1.0' }),
        result('nas1', 'OMP', 'updated', { previousVersion: '2.0.0', version: '2.1.0' }),
      ],
    },
    now
  );
  assert.equal(running.headRuns.map((r) => r.text).join(''), 'Running now · 3 of 32 done');
  const byId = Object.fromEntries(running.hosts.map((h) => [h.id, h.items]));
  // Ubuntu: its finished row, then the app it is updating right now.
  assert.deepEqual(
    byId.ubuntu.map((i) => [i.app, i.result, i.running]),
    [
      ['OMP', 'Already current', false],
      ['Codex CLI', 'Updating', true],
    ]
  );
  assert.equal(byId.ubuntu[1].tip, 'Ubuntu is updating Codex CLI now');
  // Mac is checking at the same time; it never waits for Ubuntu.
  assert.deepEqual(
    byId.mac.map((i) => [i.app, i.result, i.running]),
    [['Checking the apps', 'Running', true]]
  );
  assert.ok(!JSON.stringify(running).includes('Waiting for its turn'));
  assert.deepEqual(
    byId.windows.map((i) => i.result),
    ['Updated to 1.1.0']
  );
  // Nas1 runs alongside the others: its finished row, then the app it is checking now.
  assert.deepEqual(
    byId.nas1.map((i) => [i.app, i.result, i.running]),
    [
      ['OMP', 'Updated to 2.1.0', false],
      ['Claude Code', 'Checking', true],
    ]
  );
  assert.equal(byId.nas1[1].tip, 'Nas1 is checking Claude Code now');
  const timedOut = updateResultsView(
    {
      state: 'failed',
      startedAt: at(-30),
      finishedAt: at(-10),
      activePlatform: null,
      hosts: {
        ubuntu: { state: 'done', currentApp: null, phase: null },
        mac: { state: 'done', currentApp: null, phase: null },
        windows: { state: 'done', currentApp: null, phase: null },
        nas1: { state: 'done', currentApp: null, phase: null },
      },
      results: [
        result('nas1', 'OMP', 'unknown', { message: 'Unknown: this computer is not reachable.' }),
        result('ubuntu', 'OMP', 'unknown', { message: 'Check timed out: the app did not answer in time.' }),
        result('ubuntu', 'Muse Code', 'unknown', { message: 'Timed out: this computer did not finish in time.' }),
        result('ubuntu', 'Codex CLI', 'action_required', {
          message: 'Codex is busy with a task; run Update apps again when it is idle.',
          previousVersion: '0.160.0',
          version: '0.160.1',
        }),
      ],
    },
    now
  );
  assert.deepEqual(
    timedOut.hosts[2].items.map((i) => [i.app, i.result, i.tone]),
    [
      ['OMP', 'Check timed out', 'warn'],
      ['Muse Code', 'Timed out', 'warn'],
      ['Codex CLI', 'Codex busy, try later', 'warn'],
    ]
  );
  assert.match(timedOut.hosts[2].items[2].tip, /0\.160\.0 to 0\.160\.1/);
  assert.deepEqual(
    timedOut.hosts[0].items.map((i) => i.app),
    ['No results from this computer']
  );
  assert.deepEqual(
    timedOut.hosts[3].items.map((i) => i.result),
    ['Unknown: Nas1 not reachable']
  );
});

test('Update apps shows ZCode and T3 ACP adapters, names each adapter part and reads in-use as a wait', () => {
  const row = (platform, appLabel, appId, status, extra = {}) => ({
    appId,
    appLabel,
    platform,
    status,
    previousVersion: null,
    version: null,
    message: 'Done',
    ...extra,
  });
  const done = updateResultsView(
    {
      state: 'completed',
      startedAt: at(-30),
      finishedAt: at(-20),
      activePlatform: null,
      expectedResults: 40,
      results: [
        row('mac', 'T3 ACP adapters', 't3-acp-adapters', 'updated', {
          message: 'Updated and restarted running instances. CLI sessions reopen idle or resume an explicitly selected session.',
          parts: [
            { name: 'muse-acp', previousVersion: '0.10.0', version: '0.10.1' },
            { name: 'zcode-acp-server', previousVersion: '0.65.1', version: '0.65.1' },
          ],
        }),
        row('windows', 'ZCode', 'zcode', 'updated', {
          previousVersion: '0.64.0',
          version: '0.65.1',
          message: 'Updated: it closed, installed the update and reopened.',
        }),
        row('ubuntu', 'ZCode', 'zcode', 'action_required', {
          message: 'ZCode is in use (open, or running in a T3 session), so nothing changed; run Update apps again once it is closed.',
        }),
      ],
    },
    now
  );
  assert.equal(
    done.headRuns.map((r) => r.text).join(''),
    'Last run 20m ago · 3 results, 2 updated, 1 need action'
  );
  // An adapters row says Updated and lists each part's own version after the message.
  assert.deepEqual(
    done.hosts[0].items.map((i) => [i.app, i.result, i.tone]),
    [['T3 ACP adapters', 'Updated', 'good']]
  );
  assert.equal(
    done.hosts[0].items[0].tip,
    'Updated and restarted running instances. CLI sessions reopen idle or resume an explicitly selected session. · muse-acp 0.10.0 to 0.10.1 · zcode-acp-server version 0.65.1'
  );
  assert.deepEqual(
    done.hosts[1].items.map((i) => [i.app, i.result, i.tone, i.tip]),
    [['ZCode', 'Updated to 0.65.1', 'good', 'Updated: it closed, installed the update and reopened. · 0.64.0 to 0.65.1']]
  );
  assert.deepEqual(
    done.hosts[2].items.map((i) => [i.app, i.result, i.tone]),
    [['ZCode', 'In use, try later', 'warn']]
  );
  assert.equal(
    done.hosts[2].items[0].tip,
    'ZCode is in use (open, or running in a T3 session), so nothing changed; run Update apps again once it is closed.'
  );
  // While a run is going, the app each computer is on is named, including the two new ones.
  const running = updateResultsView(
    {
      state: 'running',
      startedAt: at(-1),
      finishedAt: null,
      activePlatform: 'mac',
      hosts: {
        mac: { state: 'running', currentApp: 't3-acp-adapters', phase: 'checking' },
        windows: { state: 'running', currentApp: 'zcode', phase: 'updating' },
      },
      expectedResults: 40,
      results: [],
    },
    now
  );
  const byId = Object.fromEntries(running.hosts.map((h) => [h.id, h.items]));
  assert.deepEqual(
    [byId.mac[0].app, byId.mac[0].result, byId.mac[0].tip],
    ['T3 ACP adapters', 'Checking', 'Mac is checking T3 ACP adapters now']
  );
  assert.deepEqual(
    [byId.windows[0].app, byId.windows[0].result, byId.windows[0].tip],
    ['ZCode', 'Updating', 'Windows is updating ZCode now']
  );
});

test('connection facts and the sign-in block say only what the browser and server report', () => {
  assert.equal(transportOf('https:', 'aac.example.test'), 'https');
  assert.equal(transportOf('http:', 'localhost'), 'loopback');
  assert.equal(transportOf('http:', '[::1]'), 'loopback');
  assert.equal(transportOf('http:', '127.0.0.1'), 'loopback');
  assert.equal(transportOf('http:', '192.0.2.10'), 'http');
  // the sign-in page's note follows the trusted local network
  assert.equal(
    transportNote('http', {
      trustedLocalNetwork: true,
      connection: { peer: '192.168.10.20', trusted: true },
    }),
    trustedNote()
  );
  assert.match(
    transportNote('http', { trustedLocalNetwork: false, connection: { trusted: false } }),
    /local network trust is off/
  );
  assert.match(
    transportNote('http', { trustedLocalNetwork: true, connection: { trusted: false } }),
    /not on your trusted local network/
  );
  assert.doesNotMatch(
    transportNote('http', { trustedLocalNetwork: false }),
    /HTTPS or an encrypted tunnel/
  );
  const signin = {
    session: {
      username: 'owner',
      sessionTimeoutHours: 24,
      expiresAt: new Date(now + 23 * 3_600_000).toISOString(),
      otherBrowsers: 2,
      passwordChangedAt: '2026-09-12T10:00:00Z',
      pairedDevices: 1,
      managedBy: 'config',
      secureTransport: true,
      secureOrigin: null,
    },
    devices: [
      {
        id: 'dev_1',
        name: 'Mac tray',
        platform: 'mac',
        appVersion: '2.1',
        pairedAt: at(-600),
        lastSeenAt: at(-2),
        lastSeenAddress: '192.0.2.20',
        rotatedAt: null,
        idleExpiresAt: at(60 * 24 * 80),
      },
    ],
    network: {
      trustLocalNetwork: true,
      trustedNetworks: ['192.168.0.0/16'],
      connection: { peer: '192.168.10.20', trusted: true },
      canTurnOn: false,
    },
    pw: {
      open: true,
      busy: false,
      done: false,
      field: 'cur',
      error: "That isn't the current password. 4 tries left before a 15-minute pause.",
      nonce: 3,
    },
    busy: '',
  };
  const vm = accountsViewModel(data([account()]), {
    now,
    username: 'owner',
    host: '192.0.2.10:3000',
    origin: 'http://192.0.2.10:3000',
    transport: 'http',
    sessionHours: 24,
    signin,
  });
  assert.equal(vm.signin.username, 'owner');
  assert.equal(vm.signin.connection, 'Plain HTTP to 192.0.2.10:3000');
  assert.equal(vm.signin.session, 'ends in 23h 0m');
  assert.equal(vm.signin.othersText, '2 signed in');
  assert.equal(vm.signin.othersEnabled, true);
  assert.equal(vm.signin.passwordWhen, 'changed Sep 12');
  assert.deepEqual(
    [
      vm.signin.passwordCan,
      vm.signin.passwordOpen,
      vm.signin.passwordField,
      vm.signin.passwordNonce,
    ],
    [true, true, 'cur', 3]
  );
  assert.equal(vm.signin.passwordOthers, '(2 signed in)');
  assert.deepEqual(
    vm.signin.devices.map((d) => [d.id, d.name, d.platform]),
    [['dev_1', 'Mac tray', 'apple']]
  );
  assert.match(
    vm.signin.devices[0].sub,
    /^Mac · version 2\.1 · last seen 2m ago from 192\.0\.2\.20$/
  );
  assert.equal(vm.signin.network.line, 'This connection: 192.168.10.20, trusted local network');
  assert.equal(vm.signin.network.note, trustedNote());
  assert.deepEqual(
    [vm.signin.network.act, vm.signin.network.actLabel],
    ['network-off', 'Turn off']
  );
  assert.equal(vm.signin.revokeAllEnabled, true);
  assert.equal(vm.connection[0].value, 'http://192.0.2.10:3000');
  assert.equal(vm.connection[1].value, 'Plain HTTP on your trusted local network');
  // after Turn off, the network answer (newer) wins over the check read at sign-in
  const turnedOff = accountsViewModel(data([account()]), {
    now,
    transport: 'http',
    check: { trustedLocalNetwork: true, connection: { peer: '192.168.10.20', trusted: true } },
    signin: {
      ...signin,
      network: {
        ...signin.network,
        trustLocalNetwork: false,
        connection: { peer: '192.168.10.20', trusted: false },
      },
    },
  });
  assert.equal(turnedOff.connection[1].value, 'Plain HTTP on your network');
  assert.equal(provider(turnedOff, 'codex').flow.note, '');
  const turnedOffFlow = accountsViewModel(data([account()]), {
    now,
    transport: 'http',
    check: { trustedLocalNetwork: true, connection: { peer: '192.168.10.20', trusted: true } },
    flows: { zai: { type: 'key-add', step: 'key' } },
    signin: {
      ...signin,
      network: {
        ...signin.network,
        trustLocalNetwork: false,
        connection: { peer: '192.168.10.20', trusted: false },
      },
    },
  });
  assert.notEqual(provider(turnedOffFlow, 'zai').flow.note, trustedNote());
  const stillOn = accountsViewModel(data([account()]), {
    now,
    transport: 'http',
    check: { trustedLocalNetwork: true, connection: { peer: '192.168.10.20', trusted: true } },
    flows: { zai: { type: 'key-add', step: 'key' } },
  });
  assert.equal(provider(stillOn, 'zai').flow.note, trustedNote());
  // without a trusted connection the password form stays closed and says why
  const untrusted = accountsViewModel(data([account()]), {
    now,
    transport: 'http',
    signin: {
      ...signin,
      session: { ...signin.session, secureTransport: false },
      network: {
        ...signin.network,
        trustLocalNetwork: false,
        connection: { peer: '192.168.10.20', trusted: false },
      },
    },
  });
  assert.equal(untrusted.signin.passwordCan, false);
  assert.equal(untrusted.signin.passwordOpen, false);
  assert.match(untrusted.signin.passwordNote, /trusted connection/);
  assert.equal(untrusted.signin.network.line, 'This connection: 192.168.10.20, not trusted');
  assert.equal(untrusted.signin.network.act, '');
  // managed by environment variables: no form
  assert.match(
    accountsViewModel(data([account()]), {
      now,
      signin: { ...signin, session: { ...signin.session, managedBy: 'env' } },
    }).signin.passwordNote,
    /environment variables/
  );
  // nothing on the page is an example value: no example devices, no example addresses
  assert.doesNotMatch(
    JSON.stringify(vm),
    /example (devices|values|address)|192\.0\.2\.10:4317|mac-host/
  );
  // no server facts yet: the block says so instead of inventing them
  const none = accountsViewModel(data([account()]), { now });
  assert.equal(none.signin.othersText, 'Not reported');
  assert.equal(none.signin.passwordCan, false);
  assert.equal(none.signin.session, 'lasts 7 days');
});

test('the trusted local network line: this computer, trusted, not trusted, and Turn on only where it is allowed', () => {
  assert.equal(
    networkView(
      {
        trustLocalNetwork: false,
        connection: { peer: '127.0.0.1', trusted: false },
        canTurnOn: true,
      },
      null,
      'loopback'
    ).line,
    'This connection: this computer'
  );
  assert.deepEqual(
    ['act', 'actLabel'].map(
      (k) =>
        networkView(
          {
            trustLocalNetwork: false,
            connection: { peer: '127.0.0.1', trusted: false },
            canTurnOn: true,
          },
          null,
          'loopback'
        )[k]
    ),
    ['network-on', 'Turn on']
  );
  const lan = networkView(
    {
      trustLocalNetwork: false,
      connection: { peer: '192.168.10.20', trusted: false },
      canTurnOn: false,
    },
    null,
    'http'
  );
  assert.equal(lan.act, '');
  assert.match(lan.note, /Turn it on there/);
  assert.equal(
    networkView(
      null,
      { trustedLocalNetwork: true, connection: { peer: '10.6.0.2', trusted: true } },
      'http'
    ).line,
    'This connection: 10.6.0.2, trusted local network'
  );
  assert.equal(networkView(null, null, 'http').known, false);
  assert.equal(
    networkView(
      { trustLocalNetwork: true, connection: { peer: '192.168.10.20', trusted: true } },
      null,
      'http',
      'network'
    ).busy,
    true
  );
  assert.deepEqual(
    devicesView(
      [{ id: 'dev_2', name: '', platform: 'windows', lastSeenAt: null, pairedAt: at(-5) }],
      now
    ).map((d) => [d.name, d.sub]),
    [['Windows tray', 'Windows · paired 5m ago, not seen since']]
  );
  assert.equal(
    devicesView([{ id: 'dev_3', platform: 'mac', lastSeenAt: null, pairedAt: null }], now)[0].sub,
    'Mac · not seen since pairing'
  );
});

test('a browser behind the LAN HTTPS proxy reads its client address and the proxy hop', () => {
  // GET /api/auth/check through the proxy: the real client, marked as proxied, never LAN-trusted.
  const check = { connection: { peer: '203.0.113.7', trusted: false, proxied: true } };
  assert.equal(transportOf('https:', 'aac.example.test'), 'https');
  assert.match(transportNote('https', check), /uses HTTPS.*encrypted/);
  assert.doesNotMatch(transportNote('https', check), /unencrypted/);
  assert.equal(
    networkView({ trustLocalNetwork: true, connection: check.connection, canTurnOn: false }, null, 'https').line,
    'This connection: 203.0.113.7, encrypted through the HTTPS proxy'
  );
  // An anonymous check through the proxy omits the owner's switch; the line still reads.
  assert.equal(networkView(null, check, 'https').line, 'This connection: 203.0.113.7, encrypted through the HTTPS proxy');
  // Without the proxy hop the same address reads as plain encrypted HTTPS.
  assert.equal(
    networkView({ trustLocalNetwork: true, connection: { peer: '203.0.113.7', trusted: false }, canTurnOn: false }, null, 'https').line,
    'This connection: 203.0.113.7, encrypted'
  );
  // A proxied request the browser reached over plain http is not called encrypted.
  assert.equal(
    networkView({ trustLocalNetwork: true, connection: check.connection, canTurnOn: false }, null, 'http').line,
    'This connection: 203.0.113.7, not trusted'
  );
});

test('flows: a Codex device-code sign-in from naming to signed in, with the code, the wait and the failures', () => {
  const name = flowView(
    'codex',
    { type: 'job-add', step: 'name', name: 'codex-4', serial: 1 },
    { now }
  );
  assert.deepEqual(
    [name.open, name.title, name.inputKind, name.inputSeed, name.cur],
    [true, 'Add a Codex account', 'name', 'codex-4', 0]
  );
  assert.deepEqual(name.steps, ['Name the profile', 'Approve the code', 'Signed in']);
  assert.deepEqual(
    name.actions.map((a) => [a.act, a.style]),
    [
      ['flow-submit', 'primary'],
      ['flow-cancel', 'ghost'],
    ]
  );
  const job = {
    id: 'job_1',
    provider: 'codex',
    kind: 'device-code',
    mode: 'add',
    state: 'waiting',
    profileName: 'codex-4',
    verification: {
      url: 'https://auth.openai.com/codex/device',
      userCode: 'ABCD-12345',
      expiresAt: at(14),
    },
    result: null,
    error: null,
  };
  const waiting = flowView(
    'codex',
    { type: 'job-add', step: 'job', name: 'codex-4', job, serial: 1 },
    { now, trustNote: trustedNote() }
  );
  assert.deepEqual(
    [waiting.codeShown, waiting.codeUrl, waiting.codeText, waiting.cur],
    [true, 'https://auth.openai.com/codex/device', 'ABCD-12345', 1]
  );
  assert.match(waiting.codeExpires, /^Code expires at /);
  assert.equal(waiting.waiting, 'Waiting for approval');
  assert.deepEqual(
    waiting.actions.map((a) => a.act),
    ['flow-open-url', 'flow-copy', 'flow-cancel']
  );
  assert.equal(waiting.note, trustedNote());
  // a redacted job (plain connection) never shows a code
  assert.equal(
    flowView(
      'codex',
      { type: 'job-add', step: 'job', job: { ...job, verification: null } },
      { now }
    ).codeShown,
    false
  );
  const ok = flowView(
    'codex',
    {
      type: 'job-add',
      step: 'job',
      name: 'codex-4',
      job: {
        ...job,
        state: 'succeeded',
        verification: null,
        result: { accountId: 'codex:codex-4', email: 'new@example.test', plan: 'pro' },
      },
    },
    { now }
  );
  assert.equal(ok.done, 'codex-4 is signed in as new@example.test');
  assert.deepEqual(
    ok.actions.map((a) => a.act),
    ['flow-done']
  );
  for (const [code, words] of [
    ['identity_mismatch', /different account/],
    ['duplicate_identity', /already saved/],
    ['timeout', /expired/],
    ['tool_missing', /not installed/],
    ['server_restarted', /restarted/],
    ['provider_denied', /refused or cancelled/],
    ['unexpected_output', /does not recognise/],
    ['write_failed', /could not be saved/],
  ]) {
    const failed = flowView(
      'codex',
      { type: 'job-add', step: 'job', job: { ...job, state: 'failed', error: { code } } },
      { now }
    );
    assert.match(failed.error, words, code);
    assert.deepEqual(
      failed.actions.map((a) => a.act),
      ['flow-retry', 'flow-cancel']
    );
  }
  const again = flowView(
    'codex',
    {
      type: 'job-again',
      step: 'job',
      email: 'one@example.test',
      job: { ...job, mode: 'signin-again' },
    },
    { now }
  );
  assert.equal(again.title, 'Approve the sign-in in any browser');
  assert.match(again.body, /history stay/);
  assert.deepEqual(again.steps, ['Approve the code', 'Signed in']);
  // a supervised sign-in asks for the code the provider shows
  const sup = flowView(
    'antigravity',
    {
      type: 'job-add',
      step: 'job',
      job: {
        ...job,
        provider: 'antigravity',
        kind: 'supervised-cli',
        state: 'awaiting_code',
        verification: {
          url: 'https://accounts.google.com/o/oauth2/auth',
          userCode: null,
          expiresAt: null,
        },
      },
    },
    { now }
  );
  assert.deepEqual([sup.inputKind, sup.codeInput], ['code', true]);
  assert.deepEqual(
    sup.actions.map((a) => a.act),
    ['flow-submit', 'flow-open-url', 'flow-cancel']
  );
  assert.equal(flowView('codex', null).open, false);
});

test('flows: Claude profiles, API keys that are never echoed, and guided app or browser sign-ins', () => {
  const claudeName = flowView('claude', { type: 'claude-add', step: 'name', name: 'claude-2' });
  assert.deepEqual(
    [claudeName.title, claudeName.inputSeed, claudeName.actions[0].label],
    ['Add a Claude account', 'claude-2', 'Continue']
  );
  const claudeEmail = flowView('claude', { type: 'claude-add', step: 'email', name: 'party' });
  assert.deepEqual(
    [claudeEmail.title, claudeEmail.inputKind, claudeEmail.actions[0].label],
    ['Which account will sign in?', 'email', 'Continue']
  );
  const claudeHost = flowView('claude', { type: 'claude-add', step: 'host', name: 'party' });
  assert.deepEqual(
    claudeHost.actions.map(a => a.label),
    ['Sign in on Mac', 'Sign in on Windows', 'Cancel']
  );
  const created = flowView('claude', { type: 'claude-add', step: 'created', name: 'party', host: 'mac', accountId: 'claude:party', opened: true });
  assert.equal(created.done, 'Profile party created');
  assert.equal(created.body, 'Sign in in the Claude window that just opened.');
  assert.deepEqual(created.actions.map(a => a.act), ['flow-recheck', 'flow-done']);
  const landed = flowView('claude', { type: 'claude-add', step: 'created', name: 'party', host: 'mac', accountId: 'claude:party', opened: true, checked: true, found: true, accountEmail: 'party@example.com' });
  assert.match(landed.body, /Signed in as party@example\.com/);
  assert.deepEqual(landed.actions.map(a => a.act), ['flow-done']);
  const key = flowView('zai', { type: 'key-add', step: 'key' }, { trustNote: trustedNote() });
  assert.deepEqual(
    [key.inputKind, key.inputPassword, key.labelField, key.inputSeed],
    ['key', true, true, '']
  );
  assert.equal(key.title, 'Add a Z.ai Coding Plan API key');
  const bad = flowView('zai', {
    type: 'key-add',
    step: 'key',
    error: { title: 'The provider refused the key', body: 'Nothing was stored.' },
  });
  assert.deepEqual(
    [bad.error, bad.errorBody],
    ['The provider refused the key', 'Nothing was stored.']
  );
  const stored = flowView('zai', {
    type: 'key-add',
    step: 'done',
    result: { check: 'ok', account: { credential: { kind: 'aac-key', last4: 'x7Qa' } } },
  });
  assert.equal(stored.done, 'Key stored, ending in x7Qa');
  const replaced = flowView('kimi-code', {
    type: 'key-replace',
    step: 'done',
    result: { check: 'unverified', account: { credential: { last4: '9999' } } },
  });
  assert.equal(replaced.done, 'Key replaced, ending in 9999');
  assert.match(replaced.body, /could not be reached/);
  assert.equal(flowView('kimi-code', { type: 'key-replace', step: 'key' }).labelField, false);
  // the flow JSON never carries a key: only the field's kind
  assert.doesNotMatch(JSON.stringify(key), /secret|sk-/);
  const cursor = flowView('cursor', {
    type: 'guide',
    accountId: 'cursor:usage',
    guide: { kind: 'open-app', platforms: ['mac'] },
  });
  assert.deepEqual(
    cursor.actions.map((a) => [a.act, a.value]),
    [
      ['flow-open-app', 'cursor:mac'],
      ['flow-recheck', 'cursor'],
      ['flow-cancel', 'cursor'],
    ]
  );
  assert.match(cursor.body, /any computer the dashboard reads/);
  const qwen = flowView('qwen', {
    type: 'guide',
    accountId: 'qwen:usage',
    guide: { kind: 'browser-extension', platform: 'windows' },
  });
  assert.match(qwen.body, /^On Windows, open the Qwen console/);
  assert.equal(
    flowView('qwen', {
      type: 'guide',
      accountId: 'qwen:usage',
      guide: { kind: 'browser-extension', platform: 'windows' },
      found: true,
    }).done,
    'Session found'
  );
});

test('flows: Delete now asks for a typed DELETE, then reports it is gone for good', () => {
  const asking = flowView('claude', {
    type: 'purge',
    step: 'asking',
    trashId: 'tr_1',
    label: 'party@example.test',
  });
  assert.equal(asking.title, 'Delete party@example.test now?');
  assert.match(asking.waiting, /Checking what deleting/);
  const type = flowView('claude', {
    type: 'purge',
    step: 'type',
    trashId: 'tr_1',
    label: 'party@example.test',
    token: 't',
    effects: [
      'Its Claude data is deleted for good on Mac and Windows.',
      'This cannot be undone. Type DELETE to confirm.',
    ],
  });
  assert.deepEqual(
    [type.inputKind, type.inputLabel, type.inputPlaceholder],
    ['purge', 'Type DELETE to confirm', 'DELETE']
  );
  assert.match(type.body, /deleted for good/);
  assert.deepEqual(
    type.actions.map((a) => [a.act, a.label, a.style]),
    [
      ['flow-submit', 'Delete now', 'danger-solid'],
      ['flow-cancel', 'Cancel', 'ghost'],
    ]
  );
  const done = flowView('claude', {
    type: 'purge',
    step: 'done',
    trashId: 'tr_1',
    label: 'party@example.test',
  });
  assert.equal(done.done, 'party@example.test deleted for good');
});

test('the line under a row: a remove to confirm with its effects, a refusal with its reason, and a request in flight', () => {
  const confirm = lineView('zai:acct:1', 'Work', {
    kind: 'confirm',
    token: 'x',
    effects: ['The stored key is deleted from Ubuntu.'],
  });
  assert.deepEqual(
    [confirm.shown, confirm.kind, confirm.lead, confirm.text],
    [true, 'confirm', 'Remove Work?', 'The stored key is deleted from Ubuntu.']
  );
  assert.deepEqual(
    confirm.actions.map((a) => [a.act, a.style]),
    [
      ['line-cancel', 'ghost'],
      ['remove-commit', 'danger-solid'],
    ]
  );
  for (const [code, words] of [
    ['account_active', /live login on its computer, so it cannot be removed\.$/],
    ['account_default', /saved default/],
    ['account_protected', /default Claude profile/],
    ['last_account', /last account/],
    ['activation_running', /another change/],
    ['signin_running', /sign-in runs/],
    ['app_running', /open in Claude/],
    ['app_state_unknown', /could not be checked/],
  ]) {
    const refused = lineView('r', 'x@example.test', { kind: 'refused', code });
    assert.equal(refused.kind, 'refuse');
    assert.match(refused.text, words, code);
    assert.deepEqual(
      refused.actions.map((a) => a.act),
      ['line-cancel']
    );
  }
  // a rename refusal shows the server's words under the row
  const renamed = lineView('r', 'x', { kind: 'rename', title: 'That was not accepted', body: 'Check what you typed.' });
  assert.deepEqual([renamed.shown, renamed.kind, renamed.lead, renamed.text], [true, 'refuse', 'That was not accepted', 'Check what you typed.']);
  assert.deepEqual(renamed.actions.map((a) => a.act), ['line-cancel']);
  assert.equal(lineView('r', 'x', { kind: 'removing' }).kind, 'busy');
  assert.equal(lineView('r', 'x', null).shown, false);
  // a row being removed fades
  const vm = accountsViewModel(
    data([account({ id: 'codex:two', capabilities: { codexProfile: 'two' } })], {
      providers: providers(),
    }),
    { now, lines: { 'codex:two': { kind: 'removing' } } }
  );
  assert.equal(row(vm, 'codex:two').gone, true);
});

test('the refresh slider is a log scale from 30 s to 60 min that snaps to its marks', () => {
  assert.equal(refreshFromPosition(0), 30);
  assert.equal(refreshFromPosition(1), 3600);
  assert.equal(refreshFromPosition(refreshPosition(300) + 0.02), 300);
  const between = refreshFromPosition((refreshPosition(300) + refreshPosition(600)) / 2);
  assert.ok(between > 300 && between < 600 && Number.isInteger(between));
  assert.equal(refreshPosition(5), 0);
});

test('each account row draws its own Show on dashboard and Show in tray, independently, in all four combinations', () => {
  const ids = ['codex:both', 'codex:dash-only', 'codex:tray-only', 'codex:neither'];
  const accounts = ids.map((id) =>
    account({
      id,
      label: id.split(':')[1],
      email: `${id.split(':')[1]}@example.test`,
      capabilities: { codexProfile: id.split(':')[1], claudeProfileId: null, claudePlatforms: [] },
    })
  );
  const settings = {
    refreshIntervalSeconds: 60,
    hiddenProviders: [],
    trayHiddenProviders: [],
    hiddenAccountIds: ['codex:dash-only', 'codex:neither'],
    trayHiddenAccountIds: ['codex:tray-only', 'codex:neither'],
    visibilityAvailable: true,
  };
  const vm = accountsViewModel(data(accounts, { providers: providers(), settings }), { now });
  // [shown on the dashboard, shown in the tray]
  assert.deepEqual(
    ids.map((id) => [row(vm, id).shownDash, row(vm, id).shownTray]),
    [
      [true, true],
      [false, true],
      [true, false],
      [false, false],
    ]
  );
  assert.ok(ids.every((id) => row(vm, id).dashEnabled && row(vm, id).trayAcctEnabled));
  assert.equal(
    row(vm, 'codex:dash-only').dashTip,
    'Show this account on the dashboard. The trays keep their own switch.'
  );
  assert.equal(
    row(vm, 'codex:tray-only').trayAcctTip,
    'Show this account in the Mac and Windows trays. The dashboard keeps its own switch.'
  );
  assert.equal(row(vm, 'codex:both').trayAcctTip, row(vm, 'codex:tray-only').trayAcctTip);
  // every row stays listed on Accounts & Settings, and the provider switches do not move
  assert.equal(provider(vm, 'codex').rows.length, 4);
  assert.deepEqual(
    [provider(vm, 'codex').visible, provider(vm, 'codex').trayVisible],
    [true, true]
  );
  // a provider hidden in the tray leaves every account's own tray switch as saved (and the reverse)
  const trayProv = accountsViewModel(
    data(accounts, {
      providers: providers(),
      settings: { ...settings, trayHiddenProviders: ['codex'], hiddenProviders: [] },
    }),
    { now }
  );
  assert.deepEqual(
    ids.map((id) => row(trayProv, id).shownTray),
    [true, true, false, false]
  );
  assert.equal(provider(trayProv, 'codex').trayVisible, false);
  // ...but drawn flat with its reason while the provider's switch wins; the dashboard switch is untouched
  assert.ok(ids.every(id => !row(trayProv, id).trayAcctEnabled && row(trayProv, id).dashEnabled));
  assert.equal(row(trayProv, 'codex:both').trayAcctTip, "Hidden with its provider. Turn the provider's switch on first.");
  assert.equal(row(trayProv, 'codex:both').dashTip, 'Show this account on the dashboard. The trays keep their own switch.');
  const dashProv = accountsViewModel(data(accounts, { providers: providers(), settings: { ...settings, hiddenProviders: ['codex'] } }), { now });
  assert.deepEqual(ids.map(id => [row(dashProv, id).shownDash, row(dashProv, id).shownTray]), [[true, true], [false, true], [true, false], [false, false]]);
  assert.ok(ids.every(id => !row(dashProv, id).dashEnabled && row(dashProv, id).trayAcctEnabled));
  assert.equal(row(dashProv, 'codex:both').dashTip, "Hidden with its provider. Turn the provider's switch on first.");
  // a save in flight holds only that kind of switch
  const waiting = accountsViewModel(data(accounts, { providers: providers(), settings }), {
    now,
    visPending: ['acct-show:codex:both'],
  });
  assert.deepEqual(
    [
      row(waiting, 'codex:both').dashEnabled,
      row(waiting, 'codex:both').trayAcctEnabled,
      provider(waiting, 'codex').toggleEnabled,
    ],
    [false, true, true]
  );
  const trayWaiting = accountsViewModel(data(accounts, { providers: providers(), settings }), {
    now,
    visPending: ['acct-tray:codex:both'],
  });
  assert.deepEqual(
    [row(trayWaiting, 'codex:both').dashEnabled, row(trayWaiting, 'codex:both').trayAcctEnabled],
    [true, false]
  );
  // a server without the tray account list: the tray switch is drawn on and flat, with its reason
  const { trayHiddenAccountIds, ...older } = settings;
  const old = accountsViewModel(data(accounts, { providers: providers(), settings: older }), {
    now,
  });
  assert.deepEqual(
    [row(old, 'codex:tray-only').shownTray, row(old, 'codex:tray-only').trayAcctEnabled],
    [true, false]
  );
  assert.equal(
    row(old, 'codex:tray-only').trayAcctTip,
    'Hiding one account in the trays is not on this server yet.'
  );
  assert.ok(trayHiddenAccountIds.length === 2);
  // the saved lists could not be read: both wait for the next refresh
  const unread = accountsViewModel(
    data(accounts, {
      providers: providers(),
      settings: { ...settings, visibilityAvailable: false },
    }),
    { now }
  );
  assert.deepEqual(
    [row(unread, 'codex:both').dashEnabled, row(unread, 'codex:both').trayAcctEnabled],
    [false, false]
  );
});

test('the session lifetime reads in days and offers the five choices', () => {
  const signin = { session: { username: 'owner', sessionTimeoutHours: 720, sessionLifetimeDays: 30 }, busy: '' };
  const vm = accountsViewModel(data([account()]), { now, transport: 'http', sessionHours: 720, signin });
  assert.equal(vm.signin.session, 'lasts 30 days');
  assert.equal(vm.signin.sessionSub, '');
  assert.deepEqual(vm.signin.lifetime, {
    value: '30',
    enabled: true,
    busy: false,
    tip: 'How long a signed-in browser stays signed in without use. Browsers already signed in keep their own session.',
  });
  const withExpiry = accountsViewModel(data([account()]), {
    now,
    transport: 'http',
    sessionHours: 8760,
    signin: { session: { ...signin.session, sessionTimeoutHours: 8760, sessionLifetimeDays: 365, expiresAt: at(60) }, busy: '' },
  });
  assert.equal(withExpiry.signin.session, 'ends in 1h 0m');
  assert.equal(withExpiry.signin.sessionSub, 'sessions last 1 year');
  assert.equal(withExpiry.signin.lifetime.value, '365');
  // without a session answer the control waits
  const unknown = accountsViewModel(data([account()]), { now, transport: 'http', signin: { session: null, busy: '' } });
  assert.equal(unknown.signin.lifetime.enabled, false);
  assert.equal(unknown.signin.connection, 'Plain HTTP to this dashboard');
});

test('a Kimi key from the app config shows no key action, only Re-check', () => {
  const accounts = [
    account({ id: 'kimi-code:acct:aa01bb02', provider: 'kimi-code', email: null, label: 'Kimi', capabilities: {} }),
  ];
  const r = registry([
    reg('kimi-code:acct:aa01bb02', 'kimi-code', {
      credential: { kind: 'config-home', homeId: 'aa01bb02' },
      actions: { replaceKey: false, signInAgain: false, recheck: true, remove: true },
    }),
  ]);
  const vm = accountsViewModel(data(accounts, { providers: providers() }), { now, registry: r });
  const kimi = row(vm, 'kimi-code:acct:aa01bb02');
  assert.equal(kimi.src, 'Signed in through the app');
  assert.deepEqual(
    kimi.actions.map((a) => [a.act, a.label, a.enabled]),
    [
      ['recheck', 'Re-check', true],
      ['remove', 'Remove', true],
    ]
  );
  // no disabled Replace key anywhere on the row
  assert.ok(!kimi.actions.some((a) => a.act === 'replace-key'));
  // the footer still says "Sign in" for the first sign-in (Qwen has no account here)
  const qwenFoot = provider(vm, 'qwen').foot;
  assert.equal(qwenFoot[0].label, 'Sign in');
});

test('the time zone control shows the saved zone and waits without preferences', () => {
  const vm = accountsViewModel(data([account()]), { now, prefs: { data: { timeZone: 'Asia/Tokyo' }, busy: '' } });
  assert.equal(vm.timezone.value, 'Asia/Tokyo');
  assert.equal(vm.timezone.enabled, true);
  assert.equal(vm.timezone.busy, false);
  assert.ok(vm.timezone.options.includes('Asia/Tokyo'));
  const waiting = accountsViewModel(data([account()]), { now, prefs: { data: null, busy: '' } });
  assert.equal(waiting.timezone.value, 'America/New_York');
  assert.equal(waiting.timezone.enabled, false);
  const saving = accountsViewModel(data([account()]), { now, prefs: { data: { timeZone: 'UTC' }, busy: 'timezone' } });
  assert.equal(saving.timezone.busy, true);
  assert.equal(saving.timezone.enabled, false);
});

test('the log sources control lists saved extras with labels and waits without preferences', () => {
  const prefs = {
    data: {
      timeZone: 'UTC',
      snapshotCleanup: { auto: true },
      usageLogSources: [
        { id: 'a', tool: 'omp', host: 'mac', path: '/Users/u/extra' },
        { id: 'c', tool: 'codex', host: 'nas1', path: '/home/u/.codex-extra' },
        { id: 'b', tool: 'jsonl', host: 'ubuntu', path: '/var/log/h', fieldMapping: { timestamp: 'ts', model: 'm' } },
      ],
    },
    busy: '',
  };
  const vm = accountsViewModel(data([account()]), { now, prefs });
  assert.equal(vm.logSources.sources.length, 3);
  assert.deepEqual(vm.logSources.sources[0], { id: 'a', tool: 'omp', toolLabel: 'OMP', host: 'mac', hostLabel: 'Mac', path: '/Users/u/extra', mapping: '' });
  assert.deepEqual([vm.logSources.sources[1].host, vm.logSources.sources[1].hostLabel], ['nas1', 'Nas1']);
  assert.equal(vm.logSources.sources[2].toolLabel, 'Generic JSONL');
  assert.equal(vm.logSources.sources[2].mapping, 'timestamp: ts, model: m');
  assert.equal(vm.logSources.enabled, true);
  assert.equal(vm.logSources.busy, false);
  assert.equal(vm.logSources.error, '');
  assert.deepEqual(vm.logSources.hosts.omp, ['ubuntu', 'mac', 'windows', 'nas1', 'alexis', 'odroid', '1070ti']);
  assert.deepEqual(vm.logSources.hosts.muse, ['ubuntu', 'mac', 'windows', 'nas1', 'alexis', 'odroid', '1070ti']);
  assert.deepEqual(vm.logSources.hosts.jsonl, ['ubuntu']);
  // the Settings host select shows labels, from the same list
  assert.deepEqual(vm.logSources.hostLabels.omp, ['Ubuntu', 'Mac', 'Windows', 'Nas1', 'Alexis PC', 'Odroid', '1070ti']);
  assert.deepEqual(vm.logSources.hostLabels.zcode, ['Ubuntu', 'Mac', 'Windows', 'Nas1', 'Alexis PC', 'Odroid', '1070ti']);
  assert.deepEqual(vm.logSources.hostLabels.jsonl, ['Ubuntu']);
  assert.deepEqual(Object.keys(vm.logSources.hostLabels), Object.keys(vm.logSources.hosts));
  const waiting = accountsViewModel(data([account()]), { now, prefs: { data: null, busy: '' } });
  assert.deepEqual(waiting.logSources.sources, []);
  assert.equal(waiting.logSources.enabled, false);
  const saving = accountsViewModel(data([account()]), { now, prefs: { data: { usageLogSources: [] }, busy: 'logsources' } });
  assert.equal(saving.logSources.busy, true);
  assert.equal(saving.logSources.enabled, false);
  const failed = accountsViewModel(data([account()]), { now, prefs: { data: { usageLogSources: [] }, busy: '', logSourcesError: 'Nope.' } });
  assert.equal(failed.logSources.error, 'Nope.');
});

test('the default-profile remove flow asks for the account email', () => {
  const v = flowView('claude', { type: 'remove-email', step: 'type', accountId: 'claude:home', name: 'home@example.com', token: 't', effects: ['Default profile.'] });
  assert.equal(v.open, true);
  assert.equal(v.title, 'Remove home@example.com?');
  assert.match(v.body, /Type the account email to confirm/);
  assert.equal(v.inputKind, 'email');
  assert.equal(v.inputLabel, 'Account email');
  assert.equal(v.actions[0].label, 'Remove');
});

test('the snapshot cleanup block shows the toggle, the button and the last note', () => {
  const vm = accountsViewModel(data([account()]), { now, prefs: { data: { snapshotCleanup: { auto: true } }, busy: '', cleanupBusy: false, cleanupNote: 'Deleted 2 older snapshots.' } });
  assert.deepEqual(vm.cleanup, {
    auto: true,
    enabled: true,
    busy: false,
    note: 'Deleted 2 older snapshots.',
    tip: 'After each history copy, the newest 3 snapshot folders per profile stay and older ones the dashboard created are deleted.',
  });
  const waiting = accountsViewModel(data([account()]), { now, prefs: { data: null, busy: '', cleanupBusy: false, cleanupNote: '' } });
  assert.equal(waiting.cleanup.enabled, false);
  assert.equal(waiting.cleanup.auto, true);
  const running = accountsViewModel(data([account()]), { now, prefs: { data: { snapshotCleanup: { auto: false } }, busy: '', cleanupBusy: true, cleanupNote: '' } });
  assert.equal(running.cleanup.auto, false);
  assert.equal(running.cleanup.busy, true);
  assert.equal(running.cleanup.enabled, false);
});

test('Claude rows say "Sign-in needed on Windows" before Open, and Open stays allowed (fake profiles)', () => {
  const profiles = [{ id: 'fake-one', mac: { canOpen: true }, windows: { canOpen: true } }];
  const r = registry([reg('claude:fake-one', 'claude', { actions: { remove: true } })]);
  const view = (extra) =>
    row(
      accountsViewModel(data([claude('fake-one', extra)], { providers: providers() }), {
        now,
        profiles,
        platform: 'mac',
        registry: r,
      }),
      'claude:fake-one'
    );
  const needs = view({ status: 'cached', signInNeeded: ['windows'] });
  assert.equal(needs.status, 'Sign-in needed on Windows');
  const [mac, windows] = needs.actions;
  assert.equal(mac.act, 'launch');
  assert.equal(mac.enabled, true);
  assert.equal(mac.style, 'default');
  assert.equal(windows.enabled, true);
  assert.equal(windows.style, 'accent-line');
  assert.match(windows.tip, /^Claude Desktop needs a sign-in on Windows\. Open shows the Claude Desktop sign-in window/);
  assert.match(windows.tip, /Claude Code sign-ins are checked separately\.$/);
  assert.equal(view({ status: 'needs_sign_in', windows: [], signInNeeded: ['mac', 'windows'] }).status, 'Sign-in needed on Mac and Windows');
  // Without the field (an older server, or every computer signed in) nothing changes.
  const plain = view({});
  assert.equal(plain.status, '');
  assert.equal(plain.actions[1].style, 'default');
  assert.doesNotMatch(plain.actions[1].tip, /Sign-in needed/);
  // Junk is ignored.
  assert.equal(view({ signInNeeded: ['ubuntu', 7] }).status, '');
});

test('installView: the Home screen app row per install mode (DESIGN-MOBILE 6.6)', () => {
  // Chromium with a captured install prompt: the copy and the Install button.
  const chromium = installView('chromium');
  assert.equal(chromium.mode, 'chromium');
  assert.equal(chromium.text, 'Install AI Account Center as an app on this device.');
  assert.equal(chromium.button, 'Install app');
  // iPhone / iPad Safari, not standalone: the Share-menu words, no button.
  const ios = installView('ios');
  assert.equal(ios.mode, 'ios');
  assert.equal(ios.text, 'In Safari, open the Share menu, then choose Add to Home Screen.');
  assert.equal(ios.button, '');
  // Standalone, or no install path, or an unknown value: no row.
  for (const mode of ['hidden', 'standalone', '', null, undefined]) {
    assert.deepEqual(installView(mode), { mode: 'hidden', button: '', text: '' });
  }
});

test('accountsViewModel: the install field ships hidden until the PWA wiring feeds it', () => {
  const vm = accountsViewModel(data([account()]), { now });
  assert.equal(vm.install, 'hidden');
});


test('server hidden flags preserve rows and independent dashboard and tray choices', () => {
  const active = account({ isActive: true, hidden: true });
  const other = account({ id: 'codex:two', hidden: true, capabilities: { codexProfile: 'two' } });
  const dto = data([active, other], { settings: { hiddenProviders: ['codex'], hiddenAccountIds: [active.id, other.id],
    trayHiddenProviders: [], trayHiddenAccountIds: [other.id] } });
  const before = structuredClone(dto);
  const vm = accountsViewModel(dto, { now });
  assert.equal('active' in row(vm, active.id), false);
  assert.equal('active' in row(vm, other.id), false);
  assert.deepEqual(dto, before);
});


test('starting jobs prepare on HTTPS without claiming that their codes were withheld', () => {
  const view = flowView('codex', { type: 'job-add', step: 'job', name: 'work', job: { state: 'starting', kind: 'device-code' } }, now, '');
  assert.match(view.waiting, /Starting/);
  assert.doesNotMatch(view.body, /trusted connection/);
});

test('connection uses the current rolling session lifetime and reports restricted open access', () => {
  const view = accountsViewModel(null, { sessionHours: 24, signin: { session: { sessionLifetimeDays: 30 }, devices: [] }, check: { accessMode: 'open' }, serverVersion: '8.10.fixture' });
  assert.equal(view.connection.find(f => f.label === 'Sessions').value, 'end after 30 days without use');
  assert.match(view.accessMessage, /ai-account-center dashboard auth setup/);
  assert.equal(view.about.version, 'Version 8.10.fixture');
});


test('unavailable removal checks show a disabled action with an honest retry reason', () => {
  const data = { accounts: [{ id: 'codex:work', provider: 'codex', email: 'work@example.test', status: 'ok', capabilities: { codexProfile: 'work' }, windows: [] }], providers: [{ id: 'codex', capabilities: { remove: true } }] };
  const view = accountsViewModel(data, { registry: { accounts: [{ id: 'codex:work', actions: { remove: false }, removeRefusal: 'unavailable' }] } });
  const remove = view.colA.find(p => p.id === 'codex').rows[0].actions.find(a => a.act === 'remove');
  assert.equal(remove.enabled, false);
  assert.equal(remove.coming, false);
  assert.match(remove.tip, /Could not check/);
});

test('update rows name their cause instead of "Failed" and show which tool ran and which copy, never its output', () => {
  const now = Date.parse('2026-11-13T05:00:00.000Z');
  const row = (platform, appId, appLabel, status, diagnostics, extra = {}) => ({
    appId, appLabel, platform, status, previousVersion: '1.0.0', version: '1.0.0', message: 'Fixed words.', diagnostics, ...extra,
  });
  const view = updateResultsView({
    state: 'completed', startedAt: '2026-11-13T04:55:00.000Z', finishedAt: '2026-11-13T04:58:00.000Z', activePlatform: null,
    results: [
      row('windows', 'cursor-cli', 'Cursor CLI', 'action_required',
        { cause: 'auth_required', reason: 'http_401', tool: 'cursor-agent', exitCode: 1, phases: { update: 650 } }),
      // A row as an older helper sent it: its command and output tail are never shown (owner decision U13).
      row('ubuntu', 'cursor-cli', 'Cursor CLI', 'failed',
        { cause: 'installer_failed', command: 'cursor-agent update --token zebraWitness', exitCode: 2, tail: 'horse battery staple' }),
      row('mac', 't3-acp-adapters', 'T3 ACP adapters', 'failed', {
        cause: 'wrong_prefix', reason: 'owner_unchanged',
        owner: { packages: [{ package: 'zcode-acp-server', manager: 'npm', prefix: '/opt/homebrew', source: 't3-config', version: '0.84.2' }],
          elsewhere: [{ package: 'zcode-acp-server', prefix: '~/.local/opt/node-v26.13.1-darwin-arm64', version: '0.84.3' }] },
      }, { version: null, previousVersion: null, parts: [{ name: 'zcode-acp-server', previousVersion: '0.84.2', version: '0.84.2' }] }),
      row('alexis', 'antigravity-acp', 'Antigravity ACP (T3)', 'failed', { cause: 'lost_session_reply', reason: 'reply_empty' }),
      row('nas1', 'antigravity-acp', 'Antigravity ACP (T3)', 'action_required', { cause: 'signin_needed', reason: 'token_storage_change', owner: { runtime: 'harness', target: 't3-offer' } },
        { previousVersion: '1.4.5', version: '1.4.5', heldVersion: '1.5.8' }),
      row('ubuntu', 'omp', 'OMP', 'current', { cause: 'none', command: 'omp update' }),
      row('nas1', 'cursor-cli', 'Cursor CLI', 'action_required', { cause: 'shadowed', reason: 'other_copy_first', owner: { executable: '~/.local/bin/cursor-agent', onPath: true, firstOnPath: '~/opt/bin/cursor-agent', firstOnPathVersion: '2026.01.01-old' } }),
      // An older helper's row: no diagnostics, the old words.
      { appId: 'muse-code', appLabel: 'Muse Code', platform: 'ubuntu', status: 'failed', previousVersion: null, version: null, message: 'The app update failed; check its supported installer.' },
    ],
  }, now);
  const item = (host, app) => view.hosts.find((h) => h.id === host).items.find((i) => i.app === app);
  const cursor = item('windows', 'Cursor CLI');
  assert.deepEqual([cursor.result, cursor.tone], ['Sign-in needed', 'warn']);
  assert.match(cursor.tip, /Cause: the app refused its sign-in \(http_401\) · ran cursor-agent · update 650ms · Installer output isn't saved; cause: the app refused its sign-in, exit code 1$/);
  const older = item('ubuntu', 'Cursor CLI');
  assert.match(older.tip, /Installer output isn't saved; cause: its installer failed, exit code 2$/);
  assert.doesNotMatch(older.tip, /zebraWitness|horse|battery|staple|--token|cursor-agent update/);
  const adapters = item('mac', 'T3 ACP adapters');
  assert.deepEqual([adapters.result, adapters.tone], ['Updated the wrong copy', 'crit']);
  assert.match(adapters.tip, /zcode-acp-server in \/opt\/homebrew \(what T3 runs\) · another zcode-acp-server in ~\/\.local\/opt\/node-v26\.13\.1-darwin-arm64 is 0\.84\.3/);
  assert.equal(item('alexis', 'Antigravity ACP (T3)').result, 'T3 reply lost');
  const hold = item('nas1', 'Antigravity ACP (T3)');
  assert.equal(hold.result, 'Sign-in needed');
  assert.match(hold.tip, /1\.5\.8 is available · version 1\.4\.5 · Cause: a new sign-in is needed \(token_storage_change\)/);
  assert.match(hold.tip, /target from T3's offer/);
  const shadow = item('nas1', 'Cursor CLI');
  assert.equal(shadow.result, 'Another copy runs');
  assert.match(shadow.tip, /~\/opt\/bin\/cursor-agent \(2026\.01\.01-old\) comes first on PATH/);
  const omp = item('ubuntu', 'OMP');
  assert.equal(omp.result, 'Already current');
  assert.doesNotMatch(omp.tip, /Cause:/);
  assert.deepEqual([item('ubuntu', 'Muse Code').result, item('ubuntu', 'Muse Code').tip], ['Failed', 'The app update failed; check its supported installer.']);
});

test("OpenCode Go with three stored keys (the owner's shape): three rows, no stand-in, nothing reads an unpinned key", () => {
  const go = (id, label, digest) =>
    account({ id, provider: 'opencode-go', providerLabel: 'OpenCode Go', label, email: null, plan: 'Go', platform: 'ubuntu', capabilities: { codexProfile: null, claudeProfileId: null, claudePlatforms: [] }, ...(digest ? {} : {}) });
  const accounts = [
    go('opencode-go:usage:cccccccc', 'Key cccccccc', true),
    go('opencode-go:acct:52f3251b', 'Account 2'),
    go('opencode-go:acct:2e034ec2', 'Account 3'),
  ];
  const r = registry([
    reg('opencode-go:usage', 'opencode-go', { label: 'OpenCode Go', credential: { kind: 'discover' }, actions: { recheck: true, remove: true } }),
    reg('opencode-go:acct:52f3251b', 'opencode-go', { label: 'Account 2', credential: { kind: 'aac-key', last4: '1111', storedOn: 'ubuntu' }, actions: { recheck: true, remove: true, replaceKey: true } }),
    reg('opencode-go:acct:2e034ec2', 'opencode-go', { label: 'Account 3', credential: { kind: 'aac-key', last4: '2222', storedOn: 'ubuntu' }, actions: { recheck: true, remove: true, replaceKey: true } }),
  ]);
  const vm = accountsViewModel(data(accounts, { providers: providers() }), { now, registry: r });
  const rows = provider(vm, 'opencode-go').rows;
  assert.deepEqual(rows.map((r) => r.id).sort(), accounts.map((a) => a.id).sort());
  assert.ok(!rows.some((r) => r.id === 'opencode-go:usage'), 'no stand-in for the discover entry');
  const perKey = row(vm, 'opencode-go:usage:cccccccc');
  assert.deepEqual(perKey.actions.map((a) => [a.act, a.value, a.enabled]), [
    ['recheck', 'opencode-go:usage:cccccccc', true],
    ['remove', 'opencode-go:usage:cccccccc', false],
  ]);
  assert.ok(perKey.actions.every((a) => !/Checking/.test(a.tip || '')), 'every control settles');
  // N1: only one stored key is unnamed here, so nothing else would stop; the tip names the computer.
  assert.equal(perKey.actions[1].tip, 'Stored on Ubuntu outside the dashboard (OMP, OpenCode or the environment). Remove it there to stop reading it.');
  assert.deepEqual([perKey.src, perKey.srcSub], ['Key stored on Ubuntu', '']);
  assert.equal(perKey.email, 'Key cccccccc');
  // nothing on the page acts on the bare discover entry, which would read a key unpinned or drop the third key
  assert.ok(!all(vm).flatMap((p) => p.rows).flatMap((r) => r.actions).some((a) => a.value === 'opencode-go:usage'));
  // the named entries keep their own actions
  assert.deepEqual(row(vm, 'opencode-go:acct:2e034ec2').actions.map((a) => [a.act, a.enabled]), [['replace-key', true], ['remove', true]]);

  // dedupe alone, or every stored key already named: the discover entry has no row and still gets no stand-in
  const named = accountsViewModel(data(accounts.slice(1), { providers: providers() }), { now, registry: r });
  assert.deepEqual(provider(named, 'opencode-go').rows.map((r) => r.id).sort(), ['opencode-go:acct:2e034ec2', 'opencode-go:acct:52f3251b']);
});

test('OpenCode Go per-key Remove tip names the computer and warns about other unnamed keys only when there are any (N1)', () => {
  const go = (id, label, extra = {}) =>
    account({ id, provider: 'opencode-go', providerLabel: 'OpenCode Go', label, email: null, plan: 'Go', platform: 'ubuntu', capabilities: { codexProfile: null, claudeProfileId: null, claudePlatforms: [] }, ...extra });
  const r = registry([
    reg('opencode-go:usage', 'opencode-go', { label: 'OpenCode Go', credential: { kind: 'discover' }, actions: { recheck: true, remove: true } }),
    reg('opencode-go:acct:52f3251b', 'opencode-go', { label: 'Account 2', credential: { kind: 'aac-key', last4: '1111', storedOn: 'ubuntu' }, actions: { recheck: true, remove: true, replaceKey: true } }),
  ]);
  const tipOf = (vm, id) => row(vm, id).actions.find((a) => a.act === 'remove').tip;
  // Two stored keys no entry names: removing the discover entry here would stop reading both.
  const two = accountsViewModel(data([go('opencode-go:usage:cccccccc', 'Key cccccccc'), go('opencode-go:usage:dddddddd', 'Key dddddddd'), go('opencode-go:acct:52f3251b', 'Account 2')], { providers: providers() }), { now, registry: r });
  for (const id of ['opencode-go:usage:cccccccc', 'opencode-go:usage:dddddddd']) {
    assert.equal(tipOf(two, id), 'Stored on Ubuntu outside the dashboard (OMP, OpenCode or the environment). Remove it there to stop reading it. Removing it here would stop reading every stored key no account names.');
    assert.deepEqual([row(two, id).src, row(two, id).srcSub], ['Key stored on Ubuntu', '']);
  }
  // One unnamed key: nothing else would stop, so the tip never mentions other keys.
  const one = accountsViewModel(data([go('opencode-go:usage:cccccccc', 'Key cccccccc'), go('opencode-go:acct:52f3251b', 'Account 2')], { providers: providers() }), { now, registry: r });
  assert.equal(tipOf(one, 'opencode-go:usage:cccccccc'), 'Stored on Ubuntu outside the dashboard (OMP, OpenCode or the environment). Remove it there to stop reading it.');
  // A key read on another computer names that computer, never the viewer's.
  const nas = accountsViewModel(data([go('opencode-go:usage:cccccccc', 'Key cccccccc', { host: 'nas1' })], { providers: providers() }), { now, registry: r });
  assert.equal(tipOf(nas, 'opencode-go:usage:cccccccc'), 'Stored on Nas1 outside the dashboard (OMP, OpenCode or the environment). Remove it there to stop reading it.');
  const nasKey = row(nas, 'opencode-go:usage:cccccccc');
  assert.deepEqual([nasKey.src, nasKey.srcSub], ['Key stored on Nas1', '']);
});

test('OpenCode Go discover row in the unreadable-store state: Remove says it stops reading unnamed keys, deletes none (N2)', () => {
  const go = (id, label, status = 'ok') =>
    account({ id, provider: 'opencode-go', providerLabel: 'OpenCode Go', label, email: null, plan: 'Go', platform: 'ubuntu', status, capabilities: { codexProfile: null, claudeProfileId: null, claudePlatforms: [] } });
  // The stores cannot be read: the server shows the discover entry as itself, with Re-check and Remove.
  const accounts = [
    go('opencode-go:usage', 'OpenCode Go', 'unavailable'),
    go('opencode-go:acct:52f3251b', 'Account 2'),
    go('opencode-go:acct:2e034ec2', 'Account 3'),
  ];
  const r = registry([
    reg('opencode-go:usage', 'opencode-go', { label: 'OpenCode Go', credential: { kind: 'discover' }, actions: { recheck: true, remove: true } }),
    reg('opencode-go:acct:52f3251b', 'opencode-go', { label: 'Account 2', credential: { kind: 'aac-key', last4: '1111', storedOn: 'ubuntu' }, actions: { recheck: true, remove: true, replaceKey: true } }),
    reg('opencode-go:acct:2e034ec2', 'opencode-go', { label: 'Account 3', credential: { kind: 'aac-key', last4: '2222', storedOn: 'ubuntu' }, actions: { recheck: true, remove: true, replaceKey: true } }),
  ]);
  const vm = accountsViewModel(data(accounts, { providers: providers() }), { now, registry: r });
  const bare = row(vm, 'opencode-go:usage');
  const remove = bare.actions.find((a) => a.act === 'remove');
  assert.equal(remove.enabled, true);
  assert.equal(remove.tip, 'Remove stops reading every stored key no account names. No stored key is deleted.');
  assert.equal(bare.src, 'Stored keys no account names');
  assert.equal(bare.srcSub, 'Ubuntu');
  // A named key's own Remove still deletes that one stored key: its tip stays.
  assert.equal(row(vm, 'opencode-go:acct:52f3251b').actions.find((a) => a.act === 'remove').tip, 'Remove deletes the stored key from the dashboard computer.');
});

test('OpenCode Go native registry response enables per-key Re-check without a bare discover parent row', () => {
  const go = (id, label) =>
    account({ id, provider: 'opencode-go', providerLabel: 'OpenCode Go', label, email: null, plan: 'Go', platform: 'ubuntu', capabilities: { codexProfile: null, claudeProfileId: null, claudePlatforms: [] } });
  const accounts = [
    go('opencode-go:usage:cccccccc', 'Key cccccccc'),
    go('opencode-go:acct:52f3251b', 'Account 2'),
    go('opencode-go:acct:2e034ec2', 'Account 3'),
  ];
  // Exact native GET /api/accounts/registry shape: no bare opencode-go:usage row, explicit stored-key descriptor.
  const r = registry([
    reg('opencode-go:usage:cccccccc', 'opencode-go', {
      label: 'Key cccccccc',
      credential: { kind: 'stored-key' },
      actions: { signInAgain: false, replaceKey: true, remove: true, open: [], recheck: true },
      removeRefusal: null,
    }),
    reg('opencode-go:acct:52f3251b', 'opencode-go', {
      label: 'Account 2',
      credential: { kind: 'aac-key', last4: '1111', storedOn: 'ubuntu' },
      actions: { signInAgain: false, replaceKey: true, remove: true, open: [], recheck: true },
      removeRefusal: null,
    }),
    reg('opencode-go:acct:2e034ec2', 'opencode-go', {
      label: 'Account 3',
      credential: { kind: 'aac-key', last4: '2222', storedOn: 'ubuntu' },
      actions: { signInAgain: false, replaceKey: true, remove: true, open: [], recheck: true },
      removeRefusal: null,
    }),
  ]);
  const vm = accountsViewModel(data(accounts, { providers: providers() }), { now, registry: r });
  const rows = provider(vm, 'opencode-go').rows;
  assert.deepEqual(rows.map((r) => r.id), [
    'opencode-go:usage:cccccccc',
    'opencode-go:acct:52f3251b',
    'opencode-go:acct:2e034ec2',
  ]);
  assert.ok(!rows.some((r) => r.id === 'opencode-go:usage'));
  const perKey = row(vm, 'opencode-go:usage:cccccccc');
  assert.equal(perKey.src, 'Key stored on this computer');
  assert.deepEqual(perKey.actions.map((a) => [a.act, a.value, a.enabled, a.coming]), [
    ['replace-key', 'opencode-go:usage:cccccccc', true, false],
    ['remove', 'opencode-go:usage:cccccccc', true, false],
  ]);
  assert.equal(perKey.actions[0].tip, 'Store a new key in AI Account Center for this account; it is checked first, and the key in the other app is never changed.');
  assert.equal(perKey.actions[1].tip, 'Remove hides this discovered key in AI Account Center. The other app keeps its key.');
  assert.equal(perKey.canRename, true);
  assert.equal(perKey.canEmail, true);
  assert.ok(perKey.actions.every((a) => !/Checking/.test(a.tip || '')));
  // Named accounts have the exact same Replace key and Remove controls as discovered keys.
  assert.deepEqual(row(vm, 'opencode-go:acct:52f3251b').actions.map((a) => [a.act, a.enabled]), [['replace-key', true], ['remove', true]]);
  assert.deepEqual(row(vm, 'opencode-go:acct:2e034ec2').actions.map((a) => [a.act, a.enabled]), [['replace-key', true], ['remove', true]]);

  // When the server disables actions on a stored-key row, they stay disabled and no stand-in appears if absent.
  const disabledReg = registry([
    reg('opencode-go:usage:cccccccc', 'opencode-go', {
      label: 'Key cccccccc',
      credential: { kind: 'stored-key' },
      actions: { signInAgain: false, replaceKey: false, remove: false, open: [], recheck: false },
      removeRefusal: null,
    }),
  ]);
  const disabledVm = accountsViewModel(data([accounts[0]], { providers: providers() }), { now, registry: disabledReg });
  assert.deepEqual(row(disabledVm, 'opencode-go:usage:cccccccc').actions.map((a) => [a.act, a.enabled]), [
    ['replace-key', false],
    ['remove', false],
  ]);
  const goneVm = accountsViewModel(data([], { providers: providers() }), { now, registry: disabledReg });
  assert.deepEqual(provider(goneVm, 'opencode-go').rows, []);
});

test('webSession capability renders write-only paste controls, masked password flow, region/team pickers, and Needs sign-in cached status', () => {
  const now = Date.parse('2026-11-26T15:00:00Z');
  const sampled = '2026-11-26T14:55:00Z';
  const expiredQwen = account({
    id: 'qwen:usage',
    provider: 'qwen',
    label: 'Qwen Token Plan',
    source: 'Pasted Qwen console session',
    status: 'needs_sign_in',
    sampledAt: sampled,
    fetchedAt: '2026-11-26T14:59:00Z',
    windows: [{ key: '5h', label: '5 hours', usedPercent: 31, remainingPercent: 69 }],
  });
  const webWallet = account({
    id: 'opencode-go:acct:9f2c41d0',
    provider: 'opencode-go',
    label: 'Key 9f2c41d0',
    source: 'Account on Ubuntu',
    status: 'ok',
    sampledAt: sampled,
    fetchedAt: sampled,
    windows: [
      { key: 'console-fiveHour', label: '5 hours', kind: 'rate_limit', usedPercent: 20, remainingPercent: 80, resetAt: at(120), windowMinutes: 300 },
      { key: 'zen-balance', label: 'Wallet', kind: 'balance', remaining: 14.5, unit: 'USD' },
    ],
  });
  const museAcct = account({
    id: 'muse:usage',
    provider: 'muse',
    email: 'dev@example.test',
    source: 'Pasted Muse Code portal session',
    status: 'ok',
    sampledAt: sampled,
    fetchedAt: sampled,
    windows: [{ key: 'window', label: 'Current usage', usedPercent: 18, remainingPercent: 82 }],
  });
  const wsProviders = providers({
    qwen: { capabilities: { webSession: true, webSessionReason: null } },
    'opencode-go': { capabilities: { webSession: true, webSessionReason: null } },
    muse: { capabilities: { webSession: true, webSessionReason: null } },
  });
  const vm = accountsViewModel(
    data([expiredQwen, webWallet, museAcct], { providers: wsProviders }),
    {
      now,
      registry: registry([
        reg('qwen:usage', 'qwen', { actions: { signInAgain: true, remove: true, recheck: true } }),
        reg('opencode-go:acct:9f2c41d0', 'opencode-go', { credential: { kind: 'aac-key', last4: 'x7Qa', storedOn: 'ubuntu' }, actions: { replaceKey: true, remove: true, recheck: true } }),
        reg('muse:usage', 'muse', { actions: { signInAgain: false, remove: true, recheck: true } }),
      ]),
    }
  );
  const qwenRow = row(vm, 'qwen:usage');
  assert.equal(qwenRow.status, 'Needs sign-in · cached');
  assert.equal(qwenRow.src, 'Pasted console session');
  assert.deepEqual(qwenRow.actions.map(a => [a.act, a.label, a.enabled]), [
    ['paste-session', 'Reconnect session', true],
    ['remove', 'Remove', true],
  ]);
  // The wallet balance rides inside the OpenCode Go key's own card, and its
  // Paste / Remove controls live on that row, never in the provider footer.
  const walletRow = row(vm, 'opencode-go:acct:9f2c41d0');
  assert.equal(walletRow.src, 'API key ending x7Qa');
  assert.deepEqual(walletRow.actions.map(a => [a.act, a.label, a.enabled]), [
    ['replace-key', 'Replace key', true],
    ['paste-session', 'Reconnect wallet', true],
    ['remove-wallet', 'Remove wallet', true],
    ['remove', 'Remove', true],
  ]);
  assert.ok(walletRow.actions[1].value === 'opencode-go:acct:9f2c41d0');
  // Device pass r45: one trash per row, the key's own Remove, kept last so the narrow card sets it beside the name;
  // Remove wallet is a compact button with its own icon in the action area beside Reconnect wallet.
  assert.deepEqual(walletRow.actions.filter(a => a.icon === 'trash').map(a => a.act), ['remove']);
  assert.equal(walletRow.actions.at(-1).act, 'remove');
  assert.deepEqual([walletRow.actions[2].kind, walletRow.actions[2].icon], ['button', 'close']);
  assert.ok(provider(vm, 'opencode-go').foot.every(a => a.act !== 'paste-session'));
  assert.ok(provider(vm, 'opencode-go').foot.some(a => a.act === 'add-key'));
  const museRow = row(vm, 'muse:usage');
  assert.equal(museRow.src, 'Pasted portal session');
  assert.equal(museRow.actions[0].act, 'paste-session');
  assert.equal(provider(vm, 'muse').foot[0].act, 'paste-session');

  // Flow view enforces masked password input and zero secret echo
  const qwenPaste = flowView('qwen', { type: 'web-session', step: 'paste', surface: 'qwen', region: 'intl', serial: 1 });
  assert.equal(qwenPaste.open, true);
  assert.equal(qwenPaste.inputPassword, true);
  assert.ok(qwenPaste.actions.some(a => a.act === 'web-session-region' && a.value === 'qwen:cn'));

  const teamPick = flowView('muse', {
    type: 'web-session',
    step: 'choose',
    surface: 'muse',
    choiceKind: 'team',
    choices: [{ id: '42', name: 'Alpha' }, { id: '99', name: 'Beta' }],
    serial: 2,
  });
  assert.equal(teamPick.title, 'Choose a Muse Code team');
  assert.deepEqual(teamPick.actions.slice(0, 2).map(a => [a.act, a.value, a.label]), [
    ['web-session-pick', 'muse:42', 'Alpha'],
    ['web-session-pick', 'muse:99', 'Beta'],
  ]);

  const saved = flowView('opencode-go', {
    type: 'web-session',
    step: 'done',
    surface: 'opencode-wallet',
    result: { check: 'ok', session: { workspaceId: 'wrk_main' } },
    serial: 3,
  });
  assert.match(saved.done, /wrk_main/);
  assert.match(saved.body, /never|no longer has it/i);
});

test('every row carries its label, and the rename pencil is offered only where the server stores one', () => {
  const vm = accountsViewModel(
    data([
      account({ id: 'codex:one', label: 'Party' }),
      claude('work'),
      account({ id: 'zai:acct:1', provider: 'zai', providerLabel: 'Z.ai', label: 'Work', email: 'work@example.test', capabilities: {} }),
      account({ id: 'antigravity:profile:a1', provider: 'antigravity', providerLabel: 'Antigravity', label: 'a@example.test', email: 'a@example.test', capabilities: { antigravityProfileId: 'a1' } }),
    ], { providers: providers() }),
    { now, registry: { accounts: [
      { id: 'zai:acct:1', provider: 'zai', label: 'Work', email: 'work@example.test', credential: { kind: 'aac-key' }, actions: {}, removeRefusal: null },
    ] } },
  );
  assert.equal(row(vm, 'codex:one').label, 'Party');
  assert.equal(row(vm, 'codex:one').canRename, true);
  assert.equal(row(vm, 'claude:work').label, 'Claude work');
  assert.equal(row(vm, 'claude:work').canRename, true);
  assert.equal(row(vm, 'zai:acct:1').label, 'Work');
  assert.equal(row(vm, 'zai:acct:1').canRename, true);
  // An Antigravity saved profile keeps its display name in the profile registry.
  assert.equal(row(vm, 'antigravity:profile:a1').canRename, true);
  // A registry-only row takes its label and rename from the registry entry.
  const regOnly = accountsViewModel(
    data([], { providers: providers() }),
    { now, registry: { accounts: [
      { id: 'zai:acct:2', provider: 'zai', label: 'Second', email: null, platform: 'ubuntu', credential: { kind: 'aac-key' }, lifecycle: { state: 'ready', jobId: null }, actions: {}, removeRefusal: null },
    ] } },
  );
  assert.equal(row(regOnly, 'zai:acct:2').label, 'Second');
  assert.equal(row(regOnly, 'zai:acct:2').canRename, true);
});

test('the rename pencil is not offered on a Claude row the rename route cannot find (no profile id)', () => {
  // A default-folder Claude profile has no id: its row id falls back to the email and the
  // route (which looks the profile up by id) would answer 404 on every save.
  const vm = accountsViewModel(
    data([
      claude('work'),
      account({ id: 'claude:solo@example.test', provider: 'claude', providerLabel: 'Claude', label: 'solo@example.test', email: 'solo@example.test', platform: 'mac', capabilities: { codexProfile: null, claudeProfileId: null, claudePlatforms: ['mac'] } }),
    ], { providers: providers() }),
    { now },
  );
  assert.equal(row(vm, 'claude:work').canRename, true);
  assert.equal(row(vm, 'claude:solo@example.test').canRename, false);
});

test('a stored wallet session whose card shows no Wallet line can still be reconnected or removed', () => {
  const wsProviders = providers({ 'opencode-go': { capabilities: { webSession: true, webSessionReason: null } } });
  const key = account({
    id: 'opencode-go:acct:9f2c41d0', provider: 'opencode-go', providerLabel: 'OpenCode Go', email: null, label: 'Key',
    source: 'API key', status: 'ok', sampledAt: at(0), fetchedAt: at(0),
    windows: [{ key: 'five_hour', label: '5-hour limit', usedPercent: 10, remainingPercent: 90 }],
    capabilities: { codexProfile: null, claudeProfileId: null, claudePlatforms: [], openCodeWalletSession: true },
  });
  const reg = { accounts: [{ id: 'opencode-go:acct:9f2c41d0', provider: 'opencode-go', label: 'Key', email: null, platform: 'ubuntu', credential: { kind: 'aac-key', last4: 'x7Qa', storedOn: 'ubuntu' }, lifecycle: { state: 'ready', jobId: null }, actions: { replaceKey: true, remove: true, recheck: true }, removeRefusal: null }] };
  const vm = accountsViewModel(data([key], { providers: wsProviders }), { now, registry: reg });
  assert.deepEqual(row(vm, 'opencode-go:acct:9f2c41d0').actions.filter(a => a.act.includes('wallet') || a.act === 'paste-session').map(a => [a.act, a.label, a.enabled]), [
    ['paste-session', 'Reconnect wallet', true],
    ['remove-wallet', 'Remove wallet', true],
  ]);
  // Device pass r45: the paste flow opened from a key's row says which key it is for.
  const flowVm = accountsViewModel(data([{ ...key, email: 'opencode.go@example.invalid', label: null }], { providers: wsProviders }),
    { now, registry: reg, flows: { 'opencode-go': { type: 'web-session', step: 'paste', surface: 'opencode-wallet', accountId: 'opencode-go:acct:9f2c41d0' } } });
  assert.equal(provider(flowVm, 'opencode-go').flow.title, 'Paste wallet session for opencode.go@example.invalid');
  // No stored session: only the paste control.
  const bare = { ...key, capabilities: { codexProfile: null, claudeProfileId: null, claudePlatforms: [] } };
  const plain = accountsViewModel(data([bare], { providers: wsProviders }), { now, registry: reg });
  assert.deepEqual(row(plain, 'opencode-go:acct:9f2c41d0').actions.filter(a => a.act.includes('wallet') || a.act === 'paste-session').map(a => [a.act, a.label]), [
    ['paste-session', 'Paste wallet session'],
  ]);
});

test('a named row shows its name over its email; an email field is offered only where the provider reports none', () => {
  const vm = accountsViewModel(
    data([
      account({ id: 'codex:one', label: 'Party' }),
      account({ id: 'opencode-go:acct:0123abcd', provider: 'opencode-go', providerLabel: 'OpenCode Go', label: 'Account 2', email: null, ownerEmail: 'go@example.test', capabilities: {} }),
      account({ id: 'opencode-go:acct:4567abcd', provider: 'opencode-go', providerLabel: 'OpenCode Go', label: 'Account 3', email: null, capabilities: {} }),
      account({ id: 'muse:usage', provider: 'muse', providerLabel: 'Muse Code', label: 'Muse Code', email: 'm@example.test', ownerEmail: 'typed@example.test', capabilities: {} }),
      account({ id: 'cursor:usage', provider: 'cursor', providerLabel: 'Cursor', label: 'Cursor', email: null, capabilities: {} }),
    ], { providers: providers() }),
    { now, registry: { accounts: [
      { id: 'opencode-go:acct:0123abcd', provider: 'opencode-go', label: 'Account 2', email: null, credential: { kind: 'aac-key' }, actions: {}, removeRefusal: null },
      { id: 'opencode-go:acct:4567abcd', provider: 'opencode-go', label: 'Account 3', email: null, credential: { kind: 'aac-key' }, actions: {}, removeRefusal: null },
      { id: 'muse:usage', provider: 'muse', label: null, email: 'm@example.test', credential: { kind: 'discover' }, actions: {}, removeRefusal: null },
      { id: 'cursor:usage', provider: 'cursor', label: null, email: null, credential: { kind: 'discover' }, actions: {}, removeRefusal: null },
    ] } },
  );
  const pick = id => { const r = row(vm, id); return [r.email, r.subEmail, r.canEmail, r.ownerEmail]; };
  // Codex reports its email: name over email, no email field
  assert.deepEqual(pick('codex:one'), ['Party', 'one@example.test', false, '']);
  // an OpenCode Go key with the owner's email: name over that email, the field seeded with it
  assert.deepEqual(pick('opencode-go:acct:0123abcd'), ['Account 2', 'go@example.test', true, 'go@example.test']);
  assert.deepEqual(pick('opencode-go:acct:4567abcd'), ['Account 3', '', true, '']);
  // the provider's email always wins over a typed one, and then no field is offered
  assert.deepEqual(pick('muse:usage'), ['m@example.test', '', false, '']);
  // a label that is only the provider's name is no name: the heading stays as it was
  assert.deepEqual(pick('cursor:usage'), ['Cursor', '', true, '']);
  assert.equal(row(vm, 'codex:one').meta, 'Pro');
});
