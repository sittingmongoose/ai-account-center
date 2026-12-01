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
    // Home composes nothing: this fixture's server offers no view, so Home is told so in one line and is given no
    // view to draw -- never numbers of its own making.
    assert.equal(ctl.emitted.some((e) => e.key === 'dashboard'), false, 'no view is ever drawn from a server that offers none');
    assert.match(ctl.last('home-refusal'), /does not offer it/, 'the page is told why Home cannot be drawn');
  } finally { ctl.c.stop(); }
});

test('Home draws only the served view: no generation prepares, a decline is the server\'s reason, a view wins', async () => {
  const { server: base } = fixtureServer();
  const dashboard = await base('GET', '/api/accounts/dashboard?platform=mac&refresh=false');
  const offered = { ...dashboard.payload, server: { version: '', commit: null, views: ['home'] } };
  const line = 'Home cannot be shown: this browser\'s number or date formats could not be proven. Refresh to try again.';
  let answer = { view: null };
  const server = async (method, path, body) => {
    if (path.startsWith('/api/views/home?')) return { payload: { schemaVersion: 1, dashboard: offered, profiles: [], antigravity: null, ...answer } };
    if (method === 'GET' && path.startsWith('/api/accounts/dashboard?')) return { payload: offered };
    return base(method, path, body);
  };
  const ctl = await loadController(server);
  try {
    // An answer with no view and no reason: nothing to draw yet, so Home keeps preparing (an empty dashboard).
    assert.equal(ctl.last('dashboard'), '', 'the preparing state is an empty dashboard, never a composed one');
    assert.equal(ctl.last('home-refusal') ?? '', '', 'and no refusal either');
    // A declined answer: the server's own line. The view the page held is not drawn under it (`home.rs` `parse`).
    answer = { view: null, decline: line };
    await ctl.command('refresh');
    assert.equal(ctl.last('home-refusal'), line);
    // A served view: the reason is cleared before the view is pushed, and the bytes are the server's.
    const view = { version: 3, sections: [], cards: [], registry: [], chrome: { statusLead: 'Updated', statusStrong: '30s ago', statusMore: 'live', statusTip: '', refreshing: false, username: '', host: '' } };
    answer = { view };
    await ctl.command('refresh');
    assert.equal(ctl.last('home-refusal'), '');
    assert.deepEqual(JSON.parse(ctl.last('dashboard')), view);
    // An answer with no view and no reason after a drawn one: the page returns to preparing rather than keep it.
    answer = { view: null };
    await ctl.command('refresh');
    assert.equal(ctl.last('dashboard'), '');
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

test('open access reads Home through the same reads', async () => {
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
    // Open mode reads the same served view (F4), never a blank "sign-in is off" Home; the first answer teaches the
    // page that Home is offered, and the read it then makes draws it without waiting for a timer.
    for (let i = 0; i < 64; i++) { const drawn = ctl.last('dashboard'); if (typeof drawn === 'string' && drawn !== '') break; await flush(1); }
    assert.deepEqual(JSON.parse(ctl.last('dashboard')), served, 'the served view, not a page-composed one');
    assert.equal(ctl.emitted.some((e) => e.key === 'signed-out'), false);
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
