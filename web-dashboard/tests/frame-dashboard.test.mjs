// The app frame's dashboard controller (public/frame-dashboard.mjs): the guards bridge.js kept, ported with it (its
// bridge-session.test.mjs): switch approvals, the held changes, sign-out, the session rotation, an ended session, open
// access, Update apps, the timers and the Back entries. What bridge.js itself did on the same scripts is replayed in
// frame-dashboard-golden.test.mjs. Synthetic data only; controller and data proof, not visual QA.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { addressCases } from './fixtures/address-cases.mjs';
import { readFile } from 'node:fs/promises';
import { installWasmSeam } from './wasm-seam-stub.mjs';
import { createFrameDashboard, installFrameDashboard, dashboardActionKinds, frameCommandKinds } from '../public/frame-dashboard.mjs';

// The page actions are the runtime's list (`leptos/src/page_actions.rs`), read through the seam.
installWasmSeam();
const PAGE_ACTIONS = new Set(JSON.parse(globalThis.aacWasm.exports.pageActionsJson()));
import { ORIGIN, flush, fixtureServer, respond, loadController } from './fixtures/frame-dashboard-fixture.mjs';

test('the controller runs only the seam\'s page actions and the header\'s Refresh and Update apps', () => {
  for (const kind of PAGE_ACTIONS) assert.equal(dashboardActionKinds().has(kind), !kind.startsWith('analytics-'), kind);
  // sign-in, the frame's navigation, theme and sign-out never go through a page action
  for (const kind of ['login', 'setup', 'navigate', 'theme', 'logout', 'auth-recheck', 'overlay-open', 'content-rect', 'refresh', 'update-apps', 'analytics-range'])
    assert.equal(dashboardActionKinds().has(kind), false, kind);
  assert.deepEqual([...frameCommandKinds()].sort(), ['refresh', 'update-apps']);
  const c = createFrameDashboard({ fetch: async () => { throw new Error('nothing is read'); } });
  for (const kind of ['login', 'navigate', 'logout', 'analytics-range', 'activate ', '']) assert.equal(c.act(kind, 'x'), false, kind);
  assert.equal(c.command('logout'), false);
  assert.equal(c.command('theme'), false);
});

test('the start draws nothing before the dashboard answers: only the page\'s loading state, no numbers', async () => {
  const { server } = fixtureServer();
  const holdDashboard = { release: null };
  const gated = async (method, path, body) => {
    if (path.startsWith('/api/accounts/dashboard?') && !holdDashboard.release) await new Promise((resolve) => { holdDashboard.release = resolve; });
    return server(method, path, body);
  };
  const starting = loadController(gated);
  await flush(16);
  assert.ok(holdDashboard.release, 'the dashboard read is in flight');
  assert.equal(await Promise.race([starting, Promise.resolve(null)]), null, 'the start waits for it');
  holdDashboard.release();
  const ctl = await starting;
  try {
    assert.ok(ctl.last('dashboard'), 'Home is drawn once it answers');
  } finally { ctl.c.stop(); }
});

test('Sign out runs while a save is in flight; a failure is said in the page\'s words and keeps the session', async () => {
  let release = null;
  const { s, server } = fixtureServer({ routes: {
    'PUT /api/accounts/settings': (body) => new Promise((resolve) => { release = () => resolve({ payload: { refreshIntervalSeconds: body.refreshIntervalSeconds } }); }),
  } });
  const ctl = await loadController(server);
  try {
    assert.equal(ctl.c.act('refresh-interval', '120s'), true);
    await flush();
    assert.ok(release, 'the interval save is in flight (busy)');
    assert.deepEqual(await ctl.c.signOut(), { ok: true });
    assert.equal(s.signedIn, false);
    release();
    await flush();
  } finally { ctl.c.stop(); }
  const failing = fixtureServer({ routes: { 'POST /api/auth/logout': () => ({ status: 500, payload: { error: 'Failed to logout' } }) } });
  const c = await loadController(failing.server);
  try {
    assert.deepEqual(await c.c.signOut(), { ok: false });
    const toast = c.toasts().at(-1);
    assert.deepEqual([toast.kind, toast.title, toast.body], ['err', 'Not signed out', 'Sign-out failed on the dashboard. Try again.']);
    assert.doesNotMatch(JSON.stringify(c.toasts()), /Failed to logout/);
    assert.equal(c.last('signed-out'), undefined, 'still signed in');
    assert.equal(c.c.state().authenticated, true);
  } finally { c.c.stop(); }
});

test('Sign out other browsers waits for requests in flight and holds new ones until the new session is set', async () => {
  let finishRefresh = null;
  const order = [];
  const { server: base } = fixtureServer();
  const server = async (method, path, body) => {
    if (method === 'GET' && path.startsWith('/api/accounts/dashboard?') && finishRefresh === null && order.includes('armed')) {
      order.push('refresh-started');
      await new Promise((resolve) => { finishRefresh = resolve; });
      order.push('refresh-finished');
    }
    if (method === 'POST' && path === '/api/auth/sessions/revoke-others') { order.push('revoke'); return { payload: { signedOutBrowsers: 1 } }; }
    if (method === 'GET' && path === '/api/auth/session' && order.includes('revoke')) order.push('session-after');
    return base(method, path, body);
  };
  const ctl = await loadController(server, { page: 'accounts' });
  try {
    order.push('armed');
    assert.equal(ctl.c.command('refresh'), true);
    await flush();
    assert.equal(ctl.c.act('others-out', ''), true);
    await flush();
    assert.ok(!order.includes('revoke'), 'the rotation waits for the refresh in flight');
    finishRefresh();
    await flush(24);
    assert.ok(order.indexOf('revoke') > order.indexOf('refresh-finished'));
    assert.ok(order.indexOf('session-after') > order.indexOf('revoke'), 'reads after it wait for the new session');
    assert.equal(ctl.last('signed-out'), undefined);
  } finally { ctl.c.stop(); }
});

test('a session that ends under the page says why once, and forgets what it read', async () => {
  for (const [revoked, reason] of [[true, 'revoked'], [false, 'ended']]) {
    const { s, server } = fixtureServer();
    const ctl = await loadController(server);
    try {
      ctl.stored.set('aac-signin-at', String(Date.now() - 60_000));
      if (revoked) s.revoked = true; else s.signedIn = false;
      await ctl.command('refresh');
      const ends = ctl.emitted.filter((e) => e.key === 'signed-out');
      assert.equal(ends.length, 1);
      const end = JSON.parse(ends[0].json);
      assert.equal(end.state, 'expired');
      if (revoked) assert.equal(end.reason, reason);
      else assert.ok(['ended', 'expired'].includes(end.reason));
      assert.equal(ctl.c.state().authenticated, false);
      assert.equal(ctl.c.state().hasData, false);
      // nothing runs after it: the ended session refuses its page's work at the door (the lifetime predicate at the
      // entry points, Sol L3)
      const calls = ctl.calls.length;
      assert.equal(ctl.c.act('refresh-interval', '60s'), false, "the page's action is refused once the session has ended");
      assert.equal(ctl.calls.length, calls);
      assert.equal(ctl.toasts().some((t) => t.title === 'Refresh failed'), false, 'no failure toast over the sign-in');
    } finally { ctl.c.stop(); }
  }
});

test('open access reads Home through the same reads and keeps Accounts restricted', async () => {
  const updated = new Date(Date.now() - 30_000).toISOString();
  const dashboard = {
    schemaVersion: 1,
    updatedAt: updated,
    accounts: [],
    providers: [],
    settings: { refreshIntervalSeconds: 60, hiddenProviders: [], hiddenAccountIds: [], trayHiddenProviders: [] },
    server: { version: '', commit: null, views: ['home'] },
  };
  const served = {
    version: 3,
    sections: [],
    cards: [],
    registry: [],
    chrome: { statusLead: 'Updated', statusStrong: '30s ago', statusMore: 'live', statusTip: '', refreshing: false, username: '', host: '' },
  };
  const server = async (method, path) => {
    if (path === '/api/auth/check') return { payload: { authenticated: false, authRequired: false, accessMode: 'open' } };
    if (path.startsWith('/api/accounts/dashboard?')) return { payload: dashboard };
    if (path.startsWith('/api/views/home?')) return { payload: { schemaVersion: 1, dashboard, profiles: [], antigravity: null, view: served } };
    if (path === '/api/accounts/settings') return { payload: { refreshIntervalSeconds: 60 } };
    if (path === '/api/accounts/preferences') return { payload: { timeZone: 'UTC' } };
    if (path === '/api/claude/desktop-profiles') return { payload: { profiles: [] } };
    if (path === '/api/antigravity/profiles') return { status: 404, payload: { code: 'not_found' } };
    return { status: 401, payload: { error: 'Authentication required', code: 'auth_required' } };
  };
  const ctl = await loadController(server, { page: 'accounts' });
  try {
    // Open mode draws the readings it can read (F4), never a blank "sign-in is off" Home.
    assert.equal(JSON.parse(ctl.last('dashboard')).chrome.statusLead, 'Updated');
    assert.equal(ctl.emitted.some((e) => e.key === 'signed-out'), false);
    assert.match(JSON.parse(ctl.last('accounts')).accessMessage, /Accounts & Settings needs dashboard sign-in/);
    // The next read asks for the server's view (the dashboard offered it) and draws exactly it.
    await ctl.command('refresh');
    assert.ok(ctl.calls.some((c) => c.path.startsWith('/api/views/home?')));
    assert.deepEqual(JSON.parse(ctl.last('dashboard')), served);
  } finally { ctl.c.stop(); }
});

test('Details draws the sheet the server built for this data, and the page\'s own when the server declines', async () => {
  const served = {
    id: 'codex:one', provider: 'codex', title: 'From the server', sub: '', subLead: '', state: 'Live',
    profile: 'one', canMac: false, canWindows: false, note: '', meters: [], amounts: [], facts: [],
    sectionId: 'codex', resetsMode: 'claim', resetRows: [], balances: [], reading: null, signIns: null,
  };
  const servedHome = {
    version: 3, sections: [], cards: [], registry: [],
    chrome: { statusLead: 'Updated', statusStrong: '30s ago', statusMore: 'live', statusTip: '', refreshing: false, username: '', host: '' },
  };
  const { server: base } = fixtureServer();
  let details = { payload: served };
  const server = async (method, path, body) => {
    if (path.startsWith('/api/views/home?')) {
      const answer = await base('GET', '/api/accounts/dashboard?platform=mac&refresh=false');
      // the cut build's dashboard names the views it builds (`withOfferedViews`)
      const dashboard = { ...answer.payload, server: { version: '', commit: null, views: ['home'] } };
      return { payload: { schemaVersion: 1, dashboard, profiles: [], antigravity: null, view: servedHome } };
    }
    if (path.startsWith('/api/views/details?')) return details;
    return base(method, path, body);
  };
  const ctl = await loadController(server, { stored: new Map([['aac.homeServerView', '1']]) });
  try {
    await ctl.act('details', 'codex:one');
    const asked = ctl.calls.find((c) => c.path.startsWith('/api/views/details?'));
    assert.ok(asked, 'the sheet asks the server for this account');
    assert.match(asked.path, /id=codex%3Aone/);
    assert.match(asked.path, /at=/);
    assert.equal(JSON.parse(ctl.last('details')).title, 'From the server');

    // A decline (a newer generation, an Open running) leaves the page's own words on screen.
    details = { status: 404, payload: { error: 'No account view is available.' } };
    await ctl.act('details-closed', '');
    await ctl.act('details', 'codex:one');
    assert.equal(JSON.parse(ctl.last('details')).title, 'one@example.test');
  } finally { ctl.c.stop(); }
});

test('Update apps: a validated 409 job is adopted and its finish reported once; a malformed one is refused', async () => {
  const { server } = fixtureServer();
  const id = '11111111-1111-4111-8111-111111111111';
  let job = null;
  const ctl = await loadController((method, path, body) => (path === '/api/app-updates/status' ? { payload: { job } } : server(method, path, body)));
  try {
    await ctl.command('update-apps');
    job = { id, state: 'failed', results: [{ status: 'unknown' }, { status: 'held' }] };
    ctl.intervals.find((t) => t.ms === 3_000).fn();
    await flush(16);
    const finishes = () => ctl.toasts().filter((t) => /App (updates|checks) finished/.test(t.title));
    assert.equal(finishes().length, 1);
    assert.equal(finishes()[0].kind, 'err');
    assert.match(finishes()[0].body, /0 updated, 0 failed, 1 unknown, 1 held/);
    ctl.c.focused();
    ctl.intervals.find((t) => t.ms === 30_000).fn();
    await flush(16);
    assert.equal(finishes().length, 1);
  } finally { ctl.c.stop(); }
  const bad = fixtureServer({ routes: { 'POST /api/app-updates/start': () => ({ status: 409, payload: { error: 'Already running', job: { id: 'invalid', state: 'running', results: [] } } }) } });
  const c = await loadController(bad.server);
  try {
    await c.command('update-apps');
    assert.ok(c.toasts().some((t) => t.kind === 'err'));
  } finally { c.c.stop(); }
});

test('Retry failed posts once, publishes busy, and adopts its 202 job', async () => {
  const id = '22222222-2222-4222-8222-222222222222';
  let posts = 0;
  let release;
  const { server } = fixtureServer({ routes: {
    'POST /api/app-updates/retry': () => {
      posts++;
      return new Promise((resolve) => {
        release = () => resolve({ status: 202, payload: { job: {
          id, state: 'running', startedAt: new Date().toISOString(), results: [],
          scope: { ubuntu: ['zcode'] },
        } } });
      });
    },
  } });
  const ctl = await loadController(server, { page: 'accounts' });
  try {
    assert.equal(ctl.c.act('update-retry', ''), true);
    assert.equal(ctl.c.act('update-retry', ''), true);
    await flush(16);
    assert.equal(posts, 1, 'the second click while the POST is in flight is ignored');
    assert.equal(ctl.last('busy'), 'true');
    assert.ok(release, 'the retry POST is in flight');
    release();
    await flush(16);
    assert.equal(ctl.last('busy'), 'false');
    // the page words the button from the job itself (accounts/update.rs); the frame pushes the job and whether
    // this press saw it finish
    const pushed = JSON.parse(ctl.last('update'));
    assert.equal(pushed.job.state, 'running');
    assert.equal(pushed.done, false);
    assert.deepEqual(JSON.parse(ctl.last('accounts')).update.hosts.map((h) => h.id), ['ubuntu']);
  } finally { ctl.c.stop(); }
});

test('Retry failed adopts only a valid 409 job and refuses job:null or a malformed state', async () => {
  const id = '22222222-2222-4222-8222-222222222222';
  const startedAt = new Date().toISOString();
  for (const state of ['running', 'failed']) {
    const { server } = fixtureServer({ routes: {
      'POST /api/app-updates/retry': () => ({
        status: 409,
        payload: { error: 'Already answered', job: { id, state, startedAt, results: [] } },
      }),
    } });
    const ctl = await loadController(server);
    try {
      assert.equal(ctl.c.act('update-retry', ''), true);
      await flush(16);
      const update = JSON.parse(ctl.last('update'));
      assert.equal(update.job?.id, id, state);
      assert.equal(update.job?.state, state, state);
      assert.equal(ctl.toasts().some((t) => t.kind === 'err'), false, state);
    } finally { ctl.c.stop(); }
  }
  for (const [name, payload] of [
    ['null', { error: 'Nothing', job: null }],
    ['state', { error: 'Bad', job: { id, state: 'unexpected', startedAt, results: [] } }],
    ['length', { error: 'Bad', job: { id, state: 'x'.repeat(17), startedAt, results: [] } }],
  ]) {
    const { server } = fixtureServer({ routes: { 'POST /api/app-updates/retry': () => ({ status: 409, payload }) } });
    const ctl = await loadController(server);
    try {
      assert.equal(ctl.c.act('update-retry', ''), true);
      await flush(16);
      assert.ok(ctl.toasts().some((t) => t.kind === 'err'), `${name} is refused`);
    } finally { ctl.c.stop(); }
  }
});

test('the timers bridge.js kept: the interval read, Accounts reads on entry', async () => {
  const { server } = fixtureServer();
  const ctl = await loadController(server);
  try {
    const dashboardReads = () => ctl.calls.filter((c) => c.path.startsWith('/api/accounts/dashboard?')).length;
    const before = dashboardReads();
    for (const t of ctl.intervals.filter((x) => x.ms === 60_000)) t.fn();
    await flush(16);
    assert.ok(dashboardReads() > before, 'the interval reads the dashboard');
    // no approval timer is left: account switching was removed
    assert.equal(ctl.intervals.some((x) => x.ms === 1_000), false);
    const updates = () => ctl.calls.filter((c) => c.path === '/api/app-updates/status').length;
    const registry = () => ctl.calls.filter((c) => c.path === '/api/accounts/registry').length;
    const [u, r] = [updates(), registry()];
    ctl.c.page('accounts');
    await flush(16);
    assert.equal(updates(), u + 1);
    assert.ok(registry() > r);
    assert.ok(JSON.parse(ctl.last('accounts')).version === 4);
    // the frame keeps the tab this device showed last (frame.rs show), for every tab: the controller leaves it alone
    assert.equal(ctl.stored.get('aac-last-page'), undefined);
  } finally { ctl.c.stop(); }
});

test('below 1280 px Details takes one Back entry; Back closes it; desktop takes none', async () => {
  for (const width of [1920, 900]) {
    {
      const { server } = fixtureServer();
      const listeners = new Map();
      const historyCalls = [];
      let state = null;
      const win = {
        location: { protocol: 'http:', hostname: '192.0.2.10', host: '192.0.2.10:3000', origin: ORIGIN, search: '', href: '' },
        navigator: { userAgent: 'Mac fixture' },
        innerWidth: width,
        localStorage: { getItem: () => null, setItem: () => {}, removeItem: () => {} },
        fetch: async (path, options = {}) => respond(await server(options.method || 'GET', path, options.body ? JSON.parse(options.body) : null)),
        CustomEvent: class { constructor(type, init) { this.type = type; this.detail = init.detail; } },
        dispatchEvent: (event) => { for (const fn of listeners.get(event.type) || []) fn(event); },
        addEventListener: (name, fn) => listeners.set(name, [...(listeners.get(name) || []), fn]),
        removeEventListener: (name, fn) => listeners.set(name, (listeners.get(name) || []).filter((f) => f !== fn)),
        history: {
          get state() { return state; },
          pushState: (s2) => { state = s2; historyCalls.push('push'); },
          back: () => { state = null; historyCalls.push('back'); for (const fn of listeners.get('popstate') || []) fn(); },
        },
        matchMedia: () => ({ matches: false }),
      };
      const views = [];
      win.addEventListener('aac-dash', (e) => views.push(e.detail));
      const ctl = installFrameDashboard(win);
      try {
        await ctl.start({ check: (await server('GET', '/api/auth/check')).payload });
        await flush(16);
        const pushes = () => historyCalls.filter((c) => c === 'push').length;
        const backs = () => historyCalls.filter((c) => c === 'back').length;
        const last = (key) => views.findLast((v) => v.key === key)?.json;
        ctl.act('details', 'codex:other'); ctl.act('details', 'codex:one'); ctl.act('details', 'codex:other');
        await flush(16);
        assert.equal(pushes(), width < 1280 ? 1 : 0, 'retargeting Details does not stack entries');
        // a Back press over Details closes it
        if (width < 1280) {
          state = null;
          for (const fn of listeners.get('popstate') || []) fn();
          await flush(16);
          assert.equal(last('details'), '');
          assert.equal(backs(), 0, 'Back already took the entry');
        }
        ctl.act('details', 'codex:other');
        await flush(16);
        assert.equal(pushes(), width < 1280 ? 2 : 0, 'opening Details again gets a new entry');
      } finally { ctl.stop(); }
    }
  }
});

test('closing Details after a tab change never takes the tab\'s own history entry', async () => {
  const listeners = new Map();
  const historyCalls = [];
  let state = null;
  const { server } = fixtureServer();
  const win = {
    location: { protocol: 'http:', hostname: '192.0.2.10', host: '192.0.2.10:3000', origin: ORIGIN, search: '', href: '' },
    navigator: { userAgent: 'Mac fixture' }, innerWidth: 900,
    localStorage: { getItem: () => null, setItem: () => {}, removeItem: () => {} },
    fetch: async (path, options = {}) => respond(await server(options.method || 'GET', path, options.body ? JSON.parse(options.body) : null)),
    CustomEvent: class { constructor(type, init) { this.type = type; this.detail = init.detail; } },
    dispatchEvent: () => {},
    addEventListener: (name, fn) => listeners.set(name, [...(listeners.get(name) || []), fn]),
    removeEventListener: () => {},
    history: { get state() { return state; }, pushState: (s2) => { state = s2; historyCalls.push('push'); }, back: () => { historyCalls.push('back'); } },
    matchMedia: () => ({ matches: false }),
  };
  const ctl = installFrameDashboard(win);
  try {
    await ctl.start({ check: (await server('GET', '/api/auth/check')).payload });
    await flush(16);
    ctl.act('details', 'codex:other');
    await flush();
    // the frame pushed a tab's entry over it (frame.rs push_history, state null)
    state = null;
    ctl.act('details-closed', '');
    await flush();
    assert.deepEqual(historyCalls, ['push'], 'no Back that would undo the tab change');
  } finally { ctl.stop(); }
});

test('Refresh calls back once its reads have answered, failed, or were not run (the header stops spinning then)', async () => {
  let finishRefresh = null;
  const { server: base } = fixtureServer();
  let hold = false;
  const server = async (method, path, body) => {
    if (hold && method === 'GET' && path.startsWith('/api/accounts/dashboard?')) await new Promise((resolve) => { finishRefresh = resolve; });
    return base(method, path, body);
  };
  const ctl = await loadController(server);
  try {
    hold = true;
    let done = 0;
    assert.equal(ctl.c.command('refresh', () => done++), true);
    await flush();
    assert.ok(finishRefresh, 'the refresh read is in flight');
    assert.equal(done, 0, 'not finished while it reads');
    hold = false;
    finishRefresh();
    await flush(16);
    assert.equal(done, 1, 'finished once, when it answered');
    // a callback that throws is not the controller's failure
    let thrown = 0;
    assert.equal(ctl.c.command('refresh', () => { thrown++; throw new Error('caller'); }), true);
    await flush(16);
    assert.equal(thrown, 1);
    assert.equal(ctl.toasts().filter((t) => t.kind === 'err').length, 0);
  } finally { ctl.c.stop(); }
  // a failed read finishes too (its words are the page's)
  const failing = fixtureServer();
  let down = false;
  const bad = await loadController((method, path, body) => (down && path.startsWith('/api/accounts/dashboard?') ? { status: 500, payload: { error: 'down' } } : failing.server(method, path, body)));
  try {
    down = true;
    let done = 0;
    assert.equal(bad.c.command('refresh', () => done++), true);
    await flush(16);
    assert.equal(done, 1);
    assert.equal(bad.toasts().at(-1)?.title, 'Refresh failed', 'the failure is said in the page\'s words');
  } finally { bad.c.stop(); }
  // stopped: refused, and the frame finishes it itself
  const stopped = createFrameDashboard({ fetch: async () => { throw new Error('nothing is read'); } });
  stopped.stop();
  assert.equal(stopped.command('refresh', () => assert.fail('a refused command is not run')), false);
});

test('stop: nothing more is read or sent', async () => {
  const { server } = fixtureServer();
  const ctl = await loadController(server);
  const [calls, out] = [ctl.calls.length, ctl.emitted.length];
  ctl.c.stop();
  assert.equal(ctl.c.act('details', 'codex:one'), false);
  assert.equal(ctl.c.command('refresh'), false);
  for (const t of ctl.intervals) t.fn();
  await flush(16);
  assert.equal(ctl.calls.length, calls);
  assert.equal(ctl.emitted.length, out);
});

test('the frame loads a page module once, not early while offline, and asks again under a new address after a failure', async () => {
  const html = await readFile(new URL('../leptos/index.html', import.meta.url), 'utf8');
  const source = html.match(/const loader = \(path, early\) => \{[\s\S]*?\n {10}\};/)?.[0];
  assert.ok(source, 'index.html defines the loader');
  const make = (online, answers) => {
    const asked = [];
    // eslint-disable-next-line no-new-func
    const loader = new Function('loadModule', 'navigator', `${source}; return loader;`)(
      (url) => { asked.push(url); return answers.shift()(url); },
      { onLine: online }
    );
    return { loader, asked };
  };
  const ok = (url) => Promise.resolve({ url });
  const fail = () => Promise.reject(new Error('offline'));
  // online and on the page's own address: asked for at once, then reused
  const a = make(true, [ok]);
  const loadA = a.loader('/frame-dashboard.mjs', true);
  assert.deepEqual(a.asked, ['/frame-dashboard.mjs']);
  assert.equal((await loadA()).url, '/frame-dashboard.mjs');
  await loadA();
  assert.equal(a.asked.length, 1, 'one load');
  // offline at start: nothing is asked for early; a failed load is asked again under a new address
  const b = make(false, [fail, ok]);
  const loadB = b.loader('/frame-dashboard.mjs', true);
  assert.deepEqual(b.asked, []);
  await assert.rejects(loadB());
  await flush();
  assert.equal((await loadB()).url, '/frame-dashboard.mjs?retry=2');
  assert.deepEqual(b.asked, ['/frame-dashboard.mjs', '/frame-dashboard.mjs?retry=2']);
  // another page's address: not early, loaded on first use
  const c = make(true, [ok]);
  c.loader('/frame-dashboard.mjs', false);
  assert.deepEqual(c.asked, []);
});

test('the frame asks for the module of the tab its address opens at once, classic addresses included', async () => {
  const html = await readFile(new URL('../leptos/index.html', import.meta.url), 'utf8');
  const source = html.match(/const startPage = \(\(path, search\) => \{[\s\S]*?\n {6}\}\)/)?.[0];
  assert.ok(source, 'index.html names the start tab');
  // eslint-disable-next-line no-new-func
  const startPage = new Function(`${source.replace('const startPage = ', 'return ')};`)();
  // lib.rs the_classic_addresses_open_the_same_tabs, case for case (encoded aliases included)
  for (const [path, search, tab] of addressCases())
    assert.equal(startPage(path, search), tab, `${path}${search}`);
});

test('each install numbers its controller and stops the one before, so a page drives only its own', async () => {
  const listeners = new Map();
  const win = {
    location: { protocol: 'http:', hostname: '192.0.2.10', host: '192.0.2.10:3000', origin: ORIGIN, search: '', href: '' },
    navigator: { userAgent: 'Mac fixture' }, innerWidth: 1440,
    localStorage: { getItem: () => null, setItem: () => {}, removeItem: () => {} },
    fetch: async () => respond({ status: 404, payload: {} }),
    CustomEvent: class { constructor(type, init) { this.type = type; this.detail = init.detail; } },
    dispatchEvent: () => {},
    addEventListener: (name, fn) => listeners.set(name, [...(listeners.get(name) || []), fn]),
    removeEventListener: (name, fn) => listeners.set(name, (listeners.get(name) || []).filter((f) => f !== fn)),
    history: { state: null, pushState: () => {}, back: () => {} },
    matchMedia: () => ({ matches: false }),
  };
  const first = installFrameDashboard(win);
  const second = installFrameDashboard(win);
  assert.ok(Number.isInteger(first.id) && first.id >= 1);
  assert.equal(second.id, first.id + 1);
  assert.equal(win.aacFrameDashboard, second);
  assert.equal(first.state().stopped, true, 'the earlier controller was stopped');
  assert.equal(first.act('details', 'codex:one'), false);
  assert.equal((listeners.get('popstate') || []).length, 1, 'only the current one listens');
  second.stop();
  assert.equal((listeners.get('popstate') || []).length, 0);
});

// ---------------------------------------------------------------- post-landing fix (Astra max M1)
// A stopped controller (signed out, its page gone) stays in the top window, unlike the old iframe, which went with its
// work. Nothing it queued, awaited or scheduled may reach the network after stop() (the browser would send it with the
// next session's cookie), nor touch the next session's views or the shared state.

test('M1: a queued write is never sent after stop, even when the reply it waited for lands in the next session', async () => {
  let release;
  let session = 1;
  const patches = [];
  const { server: base } = fixtureServer();
  const server = async (method, path, body) => {
    if (method === 'PATCH' && path === '/api/accounts/visibility') {
      patches.push({ session, body });
      if (patches.length === 1) await new Promise((resolve) => { release = resolve; });
      return { payload: { hiddenProviders: [], hiddenAccountIds: [], trayHiddenProviders: ['claude'] } };
    }
    return base(method, path, body);
  };
  const ctl = await loadController(server, { page: 'accounts' });
  // Show in tray off for Claude (its reply is held), then Show on dashboard off for Codex: queued behind it
  await ctl.act('accounts-tray', 'claude:hide');
  await ctl.act('accounts-show', 'codex:hide');
  assert.equal(patches.length, 1, 'the second save waits for the first');
  assert.deepEqual(await ctl.c.signOut(), { ok: true });
  ctl.c.stop();
  // a new session starts; then the old reply arrives
  session = 2;
  const out = ctl.emitted.length;
  release();
  await flush(24);
  assert.deepEqual(patches.map((p) => p.session), [1], 'the queued Codex save is dropped, never sent');
  assert.equal(ctl.emitted.length, out, 'and the old controller draws and says nothing');
});

test('M1: a reply that lands after stop starts nothing: no sign-in polling, no request, no timer', async () => {
  let hold = false;
  let release;
  const calls = [];
  const timers = [];
  const { server: base } = fixtureServer();
  const job = { id: 'job_aaaaaaaaaaaaaaaa', provider: 'codex', kind: 'device-code', mode: 'add', state: 'waiting', profileName: 'pending', verification: { userCode: 'ABCD-1234', url: 'https://example.test' } };
  const c = createFrameDashboard({
    fetch: async (path, options = {}) => {
      calls.push(path);
      if (hold && path === '/api/accounts/registry') {
        hold = false;
        await new Promise((resolve) => { release = resolve; });
        return respond({ payload: { providers: [], accounts: [], trash: [], jobs: [job] } });
      }
      if (path.includes('/api/accounts/signin-jobs/')) return respond({ payload: job });
      return respond(await base(options.method || 'GET', path, options.body ? JSON.parse(options.body) : null));
    },
    setTimeout: (fn, ms) => { timers.push({ fn, ms }); return timers.length; },
    clearTimeout: () => {},
    setInterval: () => 1,
    clearInterval: () => {},
  });
  await c.start({ check: (await base('GET', '/api/auth/check')).payload });
  await flush();
  hold = true;
  c.page('accounts');
  await flush();
  c.stop();
  const before = calls.length;
  const scheduled = timers.length;
  release();
  await flush(16);
  for (const timer of timers.splice(0)) timer.fn();
  await flush(16);
  assert.equal(calls.length, before, 'no request after stop');
  assert.equal(timers.length, 0, `no timer scheduled after stop (had ${scheduled} before)`);
});

test('M1 (Sol): a logout queued behind a session rotation never signs out the next session', async () => {
  // Sol max M1's sequence: a held dashboard read; Sign out other browsers waits for it (it rotates the session); Sign
  // out waits behind that rotation; the session ends elsewhere and the frame stops the controller; a new session signs
  // in; then the old read is answered.
  let holdRead = false;
  let releaseRead;
  let session = 1;
  const sent = [];
  const { s, server: base } = fixtureServer();
  const server = async (method, path, body) => {
    if (method !== 'GET') sent.push({ session, method, path });
    if (method === 'POST' && path === '/api/auth/logout') { s.signedIn = false; return { payload: { success: true } }; }
    if (method === 'POST' && path === '/api/auth/sessions/revoke-others') return { payload: { signedOutBrowsers: 1 } };
    if (holdRead && method === 'GET' && path.startsWith('/api/accounts/dashboard?')) {
      holdRead = false;
      await new Promise((resolve) => { releaseRead = resolve; });
    }
    return base(method, path, body);
  };
  const ctl = await loadController(server, { page: 'accounts' });
  holdRead = true;
  assert.equal(ctl.c.command('refresh'), true);
  await flush();
  assert.ok(releaseRead, 'a dashboard read is held');
  assert.equal(ctl.c.act('others-out', ''), true);
  await flush();
  const signingOut = ctl.c.signOut();
  await flush();
  assert.deepEqual(sent, [], 'the rotation waits for the read, and the logout for the rotation');
  // the session ends elsewhere: the frame stops the controller; then a new session signs in
  ctl.c.stop();
  session = 2;
  s.signedIn = true;
  releaseRead();
  await flush(32);
  assert.deepEqual(sent, [], 'neither the rotation nor the logout is ever sent with the new session');
  assert.equal(s.signedIn, true, 'the new session stays signed in');
  assert.deepEqual(await signingOut, { ok: false }, 'the old Sign out ends without effect');
});

test('M1 (Sol): a Claude Add that already started sends no follow-up Open after stop', async () => {
  let releaseAdd;
  const sent = [];
  const { server: base } = fixtureServer();
  const server = async (method, path, body) => {
    if (method !== 'GET') sent.push(`${method} ${path}`);
    if (method === 'POST' && path === '/api/accounts/add') {
      await new Promise((resolve) => { releaseAdd = resolve; });
      return { payload: { success: true } };
    }
    if (method === 'POST' && /\/api\/claude\/desktop-profiles\/[^/]+\/open$/.test(path)) return { status: 202, payload: { operation: { state: 'opening' } } };
    return base(method, path, body);
  };
  const ctl = await loadController(server, { page: 'accounts' });
  await ctl.act('add', 'claude');
  await ctl.act('flow-submit', 'claude\nfixture-two');
  await ctl.act('flow-submit', 'claude\nfixture.two@example.test');
  await ctl.act('claude-host', 'claude:mac');
  assert.deepEqual(sent, ['POST /api/accounts/add'], 'the profile is being created');
  ctl.c.stop();
  const out = ctl.emitted.length;
  releaseAdd();
  await flush(32);
  assert.deepEqual(sent, ['POST /api/accounts/add'], 'its Open never follows once the page has gone');
  assert.equal(ctl.emitted.length, out, 'and nothing is drawn or said');
});

test('M1: once a session ends under a request, the entry points refuse its page\'s work until the frame stops it', async () => {
  // Sol L2 / Astra L1 follow-up (g5stop-R1-L2): `act`, `command` and `page` checked only `stopped`, so between the 401
  // that ends the session and the frame's stop() a page action could still open Details and push or consume a Back
  // entry for a session that is over. The entry points use the transport's lifetime (gone) now, as `send` does.
  const { s, server } = fixtureServer();
  const ctl = await loadController(server, { page: 'home', width: 900 });
  s.revoked = true;
  await ctl.command('refresh');
  assert.ok(ctl.emitted.some((e) => e.key === 'signed-out'), 'the session ended under the refresh');
  assert.equal(ctl.c.state().stopped, false, 'the frame has not stopped the controller yet');
  const history = ctl.historyCalls.length;
  const out = ctl.emitted.length;
  assert.equal(ctl.c.act('details', 'codex:one'), false, 'a page action is refused once the session has ended');
  assert.equal(ctl.c.act('details-closed', ''), false, 'and so is closing one');
  assert.equal(ctl.c.command('refresh'), false, 'and the header\'s Refresh');
  ctl.c.page('accounts');
  await flush(16);
  assert.equal(ctl.historyCalls.length, history, 'no Back entry is pushed or consumed after session end');
  assert.equal(ctl.emitted.length, out, 'and nothing is drawn or said');
});

test('Settings "Install app": the page-captured Chromium prompt shows the row, runs once, and the row follows (bridge.js promptInstall)', async () => {
  const listeners = new Map();
  const { server } = fixtureServer();
  let prompted = 0;
  const win = {
    location: { protocol: 'http:', hostname: '192.0.2.10', host: '192.0.2.10:3000', origin: ORIGIN, search: '?e2e', href: '' },
    navigator: { userAgent: 'Linux Chromium fixture', maxTouchPoints: 0 },
    innerWidth: 1440,
    localStorage: { getItem: () => null, setItem: () => {}, removeItem: () => {} },
    fetch: async (path, options = {}) => respond(await server(options.method || 'GET', path, options.body ? JSON.parse(options.body) : null)),
    CustomEvent: class { constructor(type, init) { this.type = type; this.detail = init.detail; } },
    dispatchEvent: (event) => { for (const fn of listeners.get(event.type) || []) fn(event); },
    addEventListener: (name, fn) => listeners.set(name, [...(listeners.get(name) || []), fn]),
    removeEventListener: (name, fn) => listeners.set(name, (listeners.get(name) || []).filter((f) => f !== fn)),
    history: { state: null, pushState() {}, back() {} },
    matchMedia: () => ({ matches: false }),
  };
  const ctl = installFrameDashboard(win);
  try {
    await ctl.start({ check: (await server('GET', '/api/auth/check')).payload });
    ctl.page('accounts');
    await flush(24);
    assert.equal(win.__aacLastAccounts?.install, 'hidden', 'no prompt captured yet: no install row');
    // leptos/index.html keeps the prompt and says so
    win.__aacInstallPrompt = { prompt: async () => { prompted++; } };
    win.dispatchEvent({ type: 'aac-install' });
    await flush(8);
    assert.equal(win.__aacLastAccounts?.install, 'chromium', 'the captured prompt offers Install app');
    ctl.act('install-app', '');
    await flush(8);
    assert.equal(prompted, 1, 'the prompt is shown');
    assert.equal(win.__aacInstallPrompt, null, 'and used up');
    assert.equal(win.__aacLastAccounts?.install, 'hidden', 'the row follows');
    ctl.act('install-app', '');
    await flush(8);
    assert.equal(prompted, 1, 'a second press shows nothing');
  } finally { ctl.stop(); }
  assert.equal((listeners.get('aac-install') || []).length, 0, 'stop removes the listener');
});

// Ported from bridge-session.test.mjs when bridge.js was retired (Leptos finish, step 9).
test('the Accounts About row receives the current server version from the dashboard DTO', async () => {
  const { server } = fixtureServer();
  const ctl = await loadController(async (method, path, body) => {
    const answer = await server(method, path, body);
    if (path.startsWith('/api/accounts/dashboard?')) answer.payload.server = { version: '8.10.test' };
    return answer;
  }, { page: 'accounts' });
  try { assert.equal(JSON.parse(ctl.last('accounts')).about.version, 'Version 8.10.test'); }
  finally { ctl.c.stop(); }
});

test('an older status read cannot erase a job adopted from a 409', async () => {
  const { server } = fixtureServer();
  const id = '44444444-4444-4444-8444-444444444444';
  let hold = false;
  let release = null;
  let job = null;
  const ctl = await loadController(async (method, path, body) => {
    if (path === '/api/app-updates/start') return { status: 409, payload: { job: { id, state: 'running', startedAt: new Date().toISOString(), results: [] } } };
    if (path === '/api/app-updates/status') return hold ? new Promise((resolve) => { release = resolve; }) : { payload: { job } };
    return server(method, path, body);
  });
  try {
    hold = true;
    ctl.c.focused();
    await flush(16);
    await ctl.command('update-apps');
    hold = false;
    release({ payload: { job: null } });
    await flush(16);
    job = { id, state: 'completed', results: [{ status: 'current' }] };
    ctl.intervals.find((t) => t.ms === 3_000).fn();
    await flush(16);
    assert.equal(ctl.toasts().filter((t) => t.title === 'App checks finished').length, 1);
  } finally { ctl.c.stop(); }
});

// The server broadcasts accounts-changed on /ws after an account write (a key saved in another browser, a visibility
// save, a collection landed). Home must re-read and redraw on that hint, without a reload (home-stale-after-account-add).
test('accounts-changed hint: one coalesced re-read redraws Home; a read in flight is superseded', async () => {
  const { server: base } = fixtureServer();
  let added = false;
  let hold = null;
  const server = async (method, path, body) => {
    if (method === 'GET' && path.startsWith('/api/accounts/dashboard?')) {
      if (hold) { const gate = hold; hold = null; await gate; }
      const answer = await base(method, path, body);
      if (added) answer.payload.accounts.push({ id: 'opencode-go:fourth', provider: 'opencode-go', email: 'fourth.opencode.go@example.invalid', status: 'ok', windows: [], capabilities: {} });
      return answer;
    }
    return base(method, path, body);
  };
  const calls = [], emitted = [], timers = new Map();
  let nextId = 1;
  const c = createFrameDashboard({
    fetch: async (path, options = {}) => { calls.push({ method: options.method || 'GET', path }); return respond(await server(options.method || 'GET', path, options.body ? JSON.parse(options.body) : null)); },
    storage: { getItem: () => null, setItem: () => {}, removeItem: () => {} },
    location: { protocol: 'http:', hostname: '192.0.2.10', host: '192.0.2.10:3000', origin: ORIGIN },
    setTimeout: (fn, ms) => { const id = nextId++; timers.set(id, { fn: () => { timers.delete(id); fn(); }, ms }); return id; },
    clearTimeout: (id) => timers.delete(id),
    setInterval: () => 0,
    clearInterval: () => {},
    emit: (key, json) => emitted.push({ key, json }),
  });
  const reads = () => calls.filter((x) => x.path.startsWith('/api/accounts/dashboard?')).length;
  const last = (key) => emitted.findLast((e) => e.key === key)?.json;
  try {
    await c.start({ check: (await server('GET', '/api/auth/check')).payload });
    await flush(16);
    assert.ok(last('dashboard'), 'Home is drawn from the first read');
    const before = reads();
    added = true;
    c.accountsChanged();
    c.accountsChanged();
    await flush();
    assert.equal(reads(), before, 'the burst waits a moment before reading');
    assert.equal(timers.size, 1, 'one coalescing timer for the whole burst');
    for (const { fn } of timers.values()) fn();
    await flush(16);
    assert.equal(reads(), before + 1, 'one re-read for the burst');
    assert.ok(last('dashboard').includes('opencode-go:fourth'), 'Home is pushed the view with the added account');
    // a hint while a read is in flight: that read's answer predates the write, so it is dropped and the newer one draws
    let release;
    hold = new Promise((resolve) => { release = resolve; });
    c.command('refresh');
    await flush();
    assert.equal(hold, null, 'the manual read is in flight (held)');
    c.accountsChanged();
    for (const { fn } of timers.values()) fn();
    await flush(16);
    assert.ok(last('dashboard').includes('opencode-go:fourth'), 'the superseding read draws the added account');
    const pushed = emitted.filter((e) => e.key === 'dashboard').length;
    release();
    await flush(16);
    assert.equal(emitted.filter((e) => e.key === 'dashboard').length, pushed, 'the superseded answer draws nothing');
    assert.ok(last('dashboard').includes('opencode-go:fourth'), 'the newer view stays on screen');
    c.accountsChanged();
    assert.equal(timers.size, 1, 'a pending hint is armed');
  } finally { c.stop(); }
  assert.equal(timers.size, 0, 'stop cancels the pending hint');
});

test('the frame re-reads on the server\'s accounts-changed hint and closes its socket on stop', async () => {
  const { server: base } = fixtureServer();
  let added = false;
  const server = async (method, path, body) => {
    const answer = await base(method, path, body);
    if (added && method === 'GET' && path.startsWith('/api/accounts/dashboard?')) answer.payload.accounts.push({ id: 'opencode-go:fourth', provider: 'opencode-go', email: 'fourth.opencode.go@example.invalid', status: 'ok', windows: [], capabilities: {} });
    return answer;
  };
  const listeners = new Map(), sockets = [], calls = [];
  class Socket {
    constructor(url) { this.url = url; this.closed = false; sockets.push(this); }
    close() { this.closed = true; }
  }
  const win = {
    location: { protocol: 'http:', hostname: '192.0.2.10', host: '192.0.2.10:3000', origin: ORIGIN, search: '', href: '' },
    navigator: { userAgent: 'Mac fixture' }, innerWidth: 1440,
    localStorage: { getItem: () => null, setItem: () => {}, removeItem: () => {} },
    fetch: async (path, options = {}) => { calls.push({ method: options.method || 'GET', path }); return respond(await server(options.method || 'GET', path, options.body ? JSON.parse(options.body) : null)); },
    CustomEvent: class { constructor(type, init) { this.type = type; this.detail = init.detail; } },
    dispatchEvent: (event) => { for (const fn of listeners.get(event.type) || []) fn(event); },
    addEventListener: (name, fn) => listeners.set(name, [...(listeners.get(name) || []), fn]),
    removeEventListener: () => {},
    history: { state: null, pushState() {}, back() {} },
    matchMedia: () => ({ matches: false }),
    WebSocket: Socket,
    setTimeout: (fn, ms) => setTimeout(fn, ms),
    clearTimeout: (id) => clearTimeout(id),
  };
  const views = [];
  win.addEventListener('aac-dash', (e) => views.push(e.detail));
  const ctl = installFrameDashboard(win);
  const reads = () => calls.filter((x) => x.path.startsWith('/api/accounts/dashboard?')).length;
  const last = (key) => views.findLast((v) => v.key === key)?.json;
  const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  try {
    await ctl.start({ check: (await server('GET', '/api/auth/check')).payload });
    await flush(16);
    assert.equal(sockets.length, 1, 'the frame opens one hint socket');
    assert.equal(sockets[0].url, 'ws://192.0.2.10:3000/ws');
    sockets[0].onopen();
    const before = reads();
    sockets[0].onmessage({ data: JSON.stringify({ type: 'status-changed' }) });
    sockets[0].onmessage({ data: '{invalid' });
    await wait(350);
    assert.equal(reads(), before, 'other hints and unreadable messages read nothing');
    added = true;
    sockets[0].onmessage({ data: JSON.stringify({ type: 'accounts-changed' }) });
    await wait(400); await flush(16);
    assert.equal(reads(), before + 1, 'the hint re-reads the dashboard');
    assert.ok(last('dashboard').includes('opencode-go:fourth'), 'Home draws the added account without a reload');
    // a dropped socket reconnects and reads through the hints it missed
    sockets[0].closed = true; sockets[0].onclose(); // the browser dropped it
    await wait(1200);
    assert.equal(sockets.length, 2, 'the socket reconnects');
    sockets[1].onopen();
    await wait(400); await flush(16);
    assert.ok(reads() > before + 1, 'a reconnect reads through missed hints');
  } finally { ctl.stop(); }
  assert.ok(sockets.every((s) => s.closed), 'stop closes the hint socket');
});

test('the hint socket stops quietly when the server closes it signed out (4001)', async () => {
  const { server } = fixtureServer();
  // The reconnect is a `win.setTimeout`, so a fake map answers the question the real clock cannot: not
  // "the delay has not elapsed yet" but "no reconnect was armed at all".
  const harness = () => {
    const listeners = new Map(), sockets = [], timers = new Map();
    let nextId = 1;
    class Socket {
      constructor(url) { this.url = url; this.closed = false; sockets.push(this); }
      close() { this.closed = true; }
    }
    const win = {
      location: { protocol: 'http:', hostname: '192.0.2.10', host: '192.0.2.10:3000', origin: ORIGIN, search: '', href: '' },
      navigator: { userAgent: 'Mac fixture' }, innerWidth: 1440,
      localStorage: { getItem: () => null, setItem: () => {}, removeItem: () => {} },
      fetch: async (path, options = {}) => respond(await server(options.method || 'GET', path, options.body ? JSON.parse(options.body) : null)),
      CustomEvent: class { constructor(type, init) { this.type = type; this.detail = init.detail; } },
      dispatchEvent: (event) => { for (const fn of listeners.get(event.type) || []) fn(event); },
      addEventListener: (name, fn) => listeners.set(name, [...(listeners.get(name) || []), fn]),
      removeEventListener: () => {},
      history: { state: null, pushState() {}, back() {} },
      matchMedia: () => ({ matches: false }),
      WebSocket: Socket,
      setTimeout: (fn, ms) => { const id = nextId++; timers.set(id, { fn: () => { timers.delete(id); fn(); }, ms }); return id; },
      clearTimeout: (id) => timers.delete(id),
    };
    return { sockets, timers, ctl: installFrameDashboard(win) };
  };
  // the row: a sign-out close arms no reconnect
  const signedOut = harness();
  try {
    await signedOut.ctl.start({ check: (await server('GET', '/api/auth/check')).payload });
    await flush(16);
    assert.equal(signedOut.sockets.length, 1, 'the frame opens one hint socket');
    signedOut.sockets[0].onopen();
    const armed = signedOut.timers.size;
    // websocket.rs ends a live socket with 4001 "Signed out" when its session ends: reconnecting
    // would only collect /ws authentication failures, so the socket stops instead.
    signedOut.sockets[0].onclose({ code: 4001, reason: 'Signed out' });
    assert.equal(signedOut.timers.size, armed, 'a session the server signed out arms no reconnect');
    await flush(16);
    assert.equal(signedOut.sockets.length, 1, 'a session the server signed out is never reconnected');
  } finally { signedOut.ctl.stop(); }
  // the control, so the assertion above cannot pass on a harness that never arms a reconnect
  const dropped = harness();
  try {
    await dropped.ctl.start({ check: (await server('GET', '/api/auth/check')).payload });
    await flush(16);
    dropped.sockets[0].onopen();
    const armed = dropped.timers.size;
    dropped.sockets[0].onclose({ code: 1006 });
    assert.equal(dropped.timers.size, armed + 1, 'any other close arms one reconnect');
    const retry = [...dropped.timers.values()].at(-1);
    retry.fn();
    await flush(16);
    assert.equal(dropped.sockets.length, 2, 'the armed reconnect opens a new socket');
  } finally { dropped.ctl.stop(); }
  assert.equal(dropped.sockets[1].closed, true, 'stop closes the reconnect socket it opened');
});
