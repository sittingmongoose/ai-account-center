// The app frame's Analytics controller (public/frame-analytics.mjs) against a fake server that serves the composed
// view (GET /api/views/analytics) with made-up data. The controller builds no view: these tests cover what it owns —
// the page state, the read scheduling, the saved answers, the header tick, the freshness strip and the session.
import assert from 'node:assert/strict';
import { setImmediate } from 'node:timers/promises';
import { test } from 'node:test';
// The frame header's line is the runtime's (`dash.rs` `chromeView`): the seam stands in for wasm in Node.
import { installWasmSeam } from './wasm-seam-stub.mjs';

installWasmSeam();
import {
  createFrameAnalytics,
  installFrameAnalytics,
  analyticsCovers,
  apiQueryFor,
  apiRangeFor,
  analyticsPollDelay,
  applyAnalyticsAction,
  applyAnalyticsLayout,
  createAnalyticsPage,
  HEAD_EVERY_MS,
  LAYOUT_SETTLE_MS,
} from '../public/frame-analytics.mjs';
import { getDisplayTimeZone, setDisplayTimeZone } from '../public/time-format.mjs';

const NOW = Date.parse('2026-11-12T15:00:00Z');
const H = 3_600_000;
const D = 24 * H;

const dashboard = (extra = {}) => ({
  schemaVersion: 1,
  updatedAt: new Date(NOW - 60_000).toISOString(),
  accounts: [
    {
      id: 'codex-1',
      provider: 'codex',
      label: 'codex.one@example.invalid',
      email: 'codex.one@example.invalid',
      status: 'ok',
      windows: [],
    },
  ],
  settings: { refreshIntervalSeconds: 120, hiddenProviders: [], hiddenAccountIds: [] },
  ...extra,
});

/** The served view for one page state: the shape the route returns, with the state it was composed for echoed. */
const viewFor = (page = {}, paths = 'M0 0L10 10') => ({
  version: 7,
  head: { updated: '', range: '7d', provider: '', note: '', hasActivity: true },
  kpis: Array.from({ length: 5 }, (_, i) => ({ key: `k${i}`, label: `K${i}`, value: String(i), sub: [] })),
  quotaGroups: [],
  state: {
    range: page.range || '7d', prov: page.prov || 'all', split: !!page.split, cache: !!page.cache,
    donut: page.donut || 'tokens', heat: page.heat || 'cost', cbmSort: page.cbmSort || 'cost',
  },
  usage: { ready: true, scope: [], trend: { paths: { totalLine: paths } } },
  quota: { groups: [] },
  agenda: { columns: [] },
});

const factsFor = (over = {}) => ({
  key: '7d',
  updatedAt: new Date(NOW - 60_000).toISOString(),
  asOf: NOW - 60_000,
  stale: false,
  refreshError: null,
  refreshing: false,
  activity: { status: 'ok', refreshing: false, totals: true, scanning: false },
  refreshingRemote: [],
  scanning: [],
  readAt: NOW - 9_000,
  rangeFrom: NOW - 7 * D,
  resolution: 'hour',
  availableFrom: NOW - 30 * D,
  accountIds: ['codex-1'],
  ...over,
});

const headFor = (over = {}) => ({
  scope: 'CLI usage logs · local time (UTC) · read ',
  read: '1m ago',
  updating: false,
  updateNote: '',
  readTip: 'Logs last read 14:59.',
  date: 'Nov 6 – Nov 12',
  custom: false,
  range: '7d',
  prov: 'all',
  ...over,
});

const answerFor = ({ page = {}, paths, facts = {}, head = {} } = {}) => ({
  view: viewFor(page, paths),
  head: headFor(head),
  facts: factsFor({ key: page.range || '7d', ...facts }),
});

/** A fake server: `routes(path, opts)` answers { status, body } (or 'offline', or a promise of one). */
function fakeServer(routes) {
  const calls = [];
  const fetch = async (path, opts) => {
    calls.push({ path, headers: opts?.headers || {} });
    let answer = await routes(path, opts);
    if (answer === 'offline') throw new TypeError('Failed to fetch');
    if (!answer) answer = { status: 404, body: { error: 'Not found' } };
    return {
      ok: answer.status >= 200 && answer.status < 300,
      status: answer.status,
      headers: new Headers(answer.headers),
      json: async () => answer.body ?? null,
    };
  };
  return { fetch, raw: calls, get calls() { return calls.map((c) => c.path); } };
}

const contextOf = (call) => JSON.parse(decodeURIComponent(call?.headers?.['x-aac-analytics-context'] || '{}'));

function defaultRoutes(overrides = {}) {
  return (path, opts) => {
    const url = new URL(path, 'http://x');
    if (overrides[url.pathname]) return overrides[url.pathname](url, opts);
    if (url.pathname === '/api/views/analytics') {
      const context = contextOf(opts);
      const key = url.searchParams.get('range') || '7d';
      return { status: 200, body: answerFor({ page: context.page || {}, facts: { key, rangeFrom: context.page?.from ?? NOW - 7 * D } }) };
    }
    if (url.pathname === '/api/accounts/dashboard') return { status: 200, body: dashboard() };
    if (url.pathname === '/api/accounts/preferences') return { status: 200, body: { timeZone: 'UTC' } };
    return null;
  };
}

/** Manual timers: `run(ms)` fires what is due. */
function clock() {
  let t = NOW;
  let next = 1;
  const due = new Map();
  return {
    now: () => t,
    setTimeout: (fn, ms) => {
      const id = next++;
      due.set(id, { at: t + ms, fn });
      return id;
    },
    clearTimeout: (id) => due.delete(id),
    pending: () => [...due.values()].map((d) => d.at - t).sort((a, b) => a - b),
    async run(ms) {
      t += ms;
      for (const [id, d] of [...due])
        if (d.at <= t) {
          due.delete(id);
          d.fn();
        }
      await flushFakeResponses();
    },
  };
}
// Fake responses finish through promises. An event-loop checkpoint drains the whole
// microtask queue, and the manual clock owns every controller timer.
const flushFakeResponses = () => setImmediate();

function storage() {
  const map = new Map();
  return { getItem: (k) => (map.has(k) ? map.get(k) : null), setItem: (k, v) => map.set(k, v), removeItem: (k) => map.delete(k), map };
}

function make(routes = defaultRoutes(), opts = {}) {
  const server = fakeServer(routes);
  const c = clock();
  const sent = [];
  const views = [];
  let ended = [];
  const controller = createFrameAnalytics({
    fetch: server.fetch,
    now: c.now,
    setTimeout: c.setTimeout,
    clearTimeout: c.clearTimeout,
    emit: (key, json) => sent.push([key, json]),
    signedOut: (reason) => ended.push(reason ?? null),
    onView: (v) => views.push(v),
    ...opts,
  });
  return { controller, server, c, sent, views, ended: () => ended };
}
const keys = (sent) => sent.map(([k]) => k);
const last = (sent, key) => [...sent].reverse().find(([k]) => k === key)?.[1];

test('shown, it reads the dashboard, then serves the view: a loading state first, never zeros', async ({ mock }) => {
  mock.method(globalThis, 'setTimeout', () => {
    assert.fail('the Analytics fixture must drive timers through its manual clock');
  });
  const { controller, server, sent, views } = make();
  controller.show();
  // before any answer: only the loading state; no view, and the header says nothing until there is a reading
  assert.deepEqual(sent, [['analytics-loading', JSON.stringify({ loading: true, error: '' })]]);
  await flushFakeResponses();
  const order = server.calls;
  assert.ok(order.some((p) => p === '/api/accounts/dashboard?platform=mac&refresh=false'));
  assert.ok(order.some((p) => p.startsWith('/api/views/analytics?platform=mac&range=7d')));
  assert.ok(
    order.indexOf('/api/accounts/dashboard?platform=mac&refresh=false') < order.findIndex((p) => p.startsWith('/api/views/analytics')),
    'the dashboard is read first, so the composed view already knows what is hidden'
  );
  const emitted = keys(sent);
  assert.ok(emitted.indexOf('analytics-motion') < emitted.indexOf('analytics'), 'the motion comes just before the view');
  const view = JSON.parse(last(sent, 'analytics'));
  assert.equal(view.version, 7);
  assert.equal(last(sent, 'analytics-motion'), 'static');
  assert.equal(JSON.parse(last(sent, 'analytics-head')).read, 'just now', 'the served read instant, worded here');
  assert.deepEqual(JSON.parse(last(sent, 'analytics-loading')), { loading: false, error: '' });
  assert.equal(views.length, 1);
  const chrome = JSON.parse(last(sent, 'chrome'));
  assert.equal(chrome.statusLead, 'Updated');
  assert.equal(controller.state().intervalSeconds, 120, 'the dashboard settings set the refresh interval');
  // the freshness strip: current numbers, nothing newer on its way
  const fresh = JSON.parse(last(sent, 'analytics-fresh'));
  assert.equal(fresh.updating, false);
  assert.equal(fresh.note, '');
});

test('the request carries the page facts the composer needs: probe, the wide zone window, clock, state and sizes', async () => {
  setDisplayTimeZone('America/New_York');
  const { controller, server, c } = make(
    defaultRoutes({
      '/api/accounts/preferences': () => ({ status: 200, body: { timeZone: 'America/New_York' } }),
    })
  );
  controller.show();
  await flushFakeResponses();
  controller.act('analytics-layout', 'trend,800,300');
  controller.act('analytics-layout', 'focus,900,270');
  await c.run(LAYOUT_SETTLE_MS);
  const call = server.raw.filter((c) => c.path.startsWith('/api/views/analytics')).at(-1);
  const context = contextOf(call);
  assert.deepEqual(context.probe, [
    '-1,234.57', '1.23M', '-$1,234.50', 'Jan 5, 12:07 AM', '1:07 PM', 'Mon, Jan 5, 1:07 PM', 'Jan 5', '_abB',
  ], 'the en-US words the served view writes, whatever this browser locale is');
  assert.equal(context.zoneName, 'EST', 'the zone name labels the en-US words');
  assert.ok(context.zone.offsets.length > 1, 'the zone offsets');
  assert.ok((NOW - context.zone.from) / D >= 3700, 'the window reaches ten years back');
  assert.ok((context.zone.to - NOW) / D >= 399, 'and 400 days ahead');
  assert.equal(context.zoneName.length > 0, true);
  assert.ok(Math.abs(context.now - NOW) <= LAYOUT_SETTLE_MS, 'the page clock travels with the request');
  assert.deepEqual(context.page, {
    range: '7d', from: null, to: null, prov: 'all', split: false, cache: false,
    donut: 'tokens', heat: 'cost', cbmSort: 'cost', open: [], compare: [], collapsed: [], donutOpen: [],
  });
  assert.ok(context.sizes.trend, 'the chart boxes the page reported');
  assert.equal(context.sizes.focus.w, 900);
  assert.equal(context.dashboard.schemaVersion, 1, 'the dashboard the view is composed with');
  setDisplayTimeZone('UTC');
});

test('the Analytics context header encodes Unicode dashboard words', async () => {
  const label = 'Quota\u202fwith\u00a0spaces';
  const { controller, server } = make(defaultRoutes({
    '/api/accounts/dashboard': () => ({ status: 200, body: dashboard({ accounts: [{ label }] }) }),
  }));
  controller.show();
  await flushFakeResponses();
  const call = server.raw.findLast(({ path }) => path.startsWith('/api/views/analytics'));
  const encoded = call.headers['x-aac-analytics-context'];
  assert.match(encoded, /^%7B[\x20-\x7e]+$/);
  assert.equal(JSON.parse(decodeURIComponent(encoded)).dashboard.accounts[0].label, label);
  controller.stop();
});

test('the display time zone is applied before the view is requested', async () => {
  setDisplayTimeZone('America/New_York');
  const { controller, server } = make(
    defaultRoutes({
      '/api/accounts/preferences': () => ({ status: 200, body: { timeZone: 'Europe/Berlin' } }),
    })
  );
  controller.show();
  await flushFakeResponses();
  assert.equal(getDisplayTimeZone(), 'Europe/Berlin');
  const context = contextOf(server.raw.filter((c) => c.path.startsWith('/api/views/analytics')).at(-1));
  assert.ok(context.zoneName, 'the zone name the words are written in');
  setDisplayTimeZone('UTC');
});

test('a range the served view does not hold is read; a page-state change composes a new view', async () => {
  const { controller, server, sent } = make();
  controller.show();
  await flushFakeResponses();
  const before = server.calls.length;
  assert.equal(controller.act('analytics-range', '30d'), true);
  await flushFakeResponses();
  assert.equal(controller.state().range, '30d');
  assert.ok(server.calls.slice(before).some((p) => p.includes('range=30d')), 'a 30-day range is read');
  assert.equal(JSON.parse(last(sent, 'analytics')).state.range, '30d');
  assert.equal(last(sent, 'analytics-motion'), 'morph', 'the same trend box and sample count glide');
  // a provider change moves the composed blocks: a new view, never a local re-draw
  const n = server.calls.length;
  controller.act('analytics-provider', 'codex');
  await flushFakeResponses();
  assert.ok(server.calls.length > n, 'the provider change is composed');
  const context = contextOf(server.raw.filter((c) => c.path.startsWith('/api/views/analytics')).at(-1));
  assert.equal(context.page.prov, 'codex');
  assert.equal(JSON.parse(last(sent, 'analytics')).state.prov, 'codex');
  // refused values change nothing
  const m = server.calls.length;
  assert.equal(controller.act('analytics-range', 'forever'), true);
  assert.equal(controller.act('analytics-provider', 'Not An Id'), true);
  assert.equal(controller.act('analytics-focus', 'no-such-account'), true);
  await flushFakeResponses();
  assert.equal(server.calls.length, m);
  assert.equal(controller.state().prov, 'codex');
  assert.equal(controller.act('remove', 'codex:one'), false);
  // a known account opens its focus chart: composed
  controller.act('analytics-focus', 'codex-1');
  await flushFakeResponses();
  assert.equal(server.calls.length > m, true);
});

test('a layout report composes once after it settles; the same box again reads nothing', async () => {
  const { controller, server, c, views } = make();
  controller.show();
  await flushFakeResponses();
  const drawn = views.length;
  const n = server.calls.length;
  controller.act('analytics-layout', 'trend,800,300');
  controller.act('analytics-layout', 'trend,800,300');
  assert.equal(views.length, drawn);
  await c.run(LAYOUT_SETTLE_MS);
  assert.equal(views.length, drawn + 1);
  assert.ok(server.calls.length > n);
  // the state says which boxes the answer on screen was composed for (the kit waits for that)
  assert.deepEqual(controller.state().sizes.trend, { w: 800, h: 300 });
  assert.deepEqual(controller.state().composedSizes.trend, { w: 800, h: 300 });
  // the page reports the same box again: nothing to compose
  const m = server.calls.length;
  controller.act('analytics-layout', 'trend,800,300');
  await c.run(LAYOUT_SETTLE_MS);
  assert.equal(server.calls.length, m);
});

test('a trend with the same sample count and box glides (morph); a different one is static', async () => {
  let paths = 'M0 0L10 10';
  const { controller, sent, c } = make(
    defaultRoutes({
      '/api/views/analytics': (url, opts) => {
        const context = contextOf(opts);
        return { status: 200, body: answerFor({ page: context.page || {}, paths }) };
      },
    })
  );
  controller.show();
  await flushFakeResponses();
  controller.act('analytics-layout', 'trend,800,300');
  await c.run(LAYOUT_SETTLE_MS);
  assert.equal(last(sent, 'analytics-motion'), 'static', 'the trend box changed: no glide');
  controller.act('analytics-provider', 'codex');
  await flushFakeResponses();
  assert.equal(last(sent, 'analytics-motion'), 'morph', 'same shape and box still glides');
  paths = 'M0 0L10 10L20 5';
  controller.act('analytics-provider', 'claude');
  await flushFakeResponses();
  assert.equal(last(sent, 'analytics-motion'), 'static', 'a different sample count cannot glide');
});

test('reduced motion never glides', async () => {
  let n = 0;
  const { controller, sent, c } = make(
    defaultRoutes({
      '/api/views/analytics': (url, opts) => {
        const context = contextOf(opts);
        n++;
        return { status: 200, body: answerFor({ page: context.page || {}, paths: 'M0 0L10 10' }) };
      },
    }),
    { reducedMotion: () => true }
  );
  controller.show();
  await flushFakeResponses();
  controller.act('analytics-layout', 'trend,800,300');
  await c.run(LAYOUT_SETTLE_MS);
  assert.equal(n > 1, true);
  assert.equal(last(sent, 'analytics-motion'), 'static');
});

test('a loading answer polls on the read steps, then once a minute with totals', async () => {
  let calls = 0;
  const { controller, server, c } = make(
    defaultRoutes({
      '/api/views/analytics': (url, opts) => {
        const context = contextOf(opts);
        calls++;
        return {
          status: 200,
          body: answerFor({
            page: context.page || {},
            facts: { activity: { status: 'loading', refreshing: true, totals: calls > 1, scanning: false } },
          }),
        };
      },
    })
  );
  controller.show();
  await flushFakeResponses();
  const first = server.calls.length;
  await c.run(2000);
  assert.ok(server.calls.length > first, 'the first numbers are read again after 2 s');
  await c.run(60000);
  const after = server.calls.length;
  await c.run(60000);
  assert.ok(server.calls.length > after, 'with totals, every minute');
});

test('a stale answer the server could not update reads again after 15 s', async () => {
  assert.equal(analyticsPollDelay({ facts: { stale: true, refreshError: 'boom', activity: {} } }), 15_000);
  assert.equal(analyticsPollDelay({ facts: { stale: true, activity: {} } }, 2000), 2000);
  assert.equal(analyticsPollDelay({ facts: { stale: true, activity: {} } }, 20_000), 5000);
  assert.equal(analyticsPollDelay({ facts: { stale: true, activity: {} } }, 60_000), 10000);
  assert.equal(analyticsPollDelay({ facts: { activity: { status: 'ok' } } }), 0);
});

test('a retryable 503 reads again after its Retry-After, and the strip says the read failed', async () => {
  let fail = true;
  const { controller, server, sent, c } = make(
    defaultRoutes({
      '/api/views/analytics': (url, opts) => {
        const context = contextOf(opts);
        if (fail) return { status: 503, headers: { 'Retry-After': '2' }, body: { error: 'Account analytics could not be read safely. Try again.', code: 'analytics_unavailable' } };
        return { status: 200, body: answerFor({ page: context.page || {} }) };
      },
    })
  );
  controller.show();
  await flushFakeResponses();
  assert.equal(JSON.parse(last(sent, 'analytics-loading')).error.includes('could not be read safely'), true);
  const n = server.calls.length;
  await c.run(2000);
  assert.ok(server.calls.length > n, 'the retry-after is honoured');
  fail = false;
  await c.run(2000);
  await flushFakeResponses();
  assert.equal(JSON.parse(last(sent, 'analytics-loading')).loading, false);
  assert.ok(last(sent, 'analytics'), 'the view is drawn after the retry');
});

test('a failed read over numbers on screen words the strip, never a blank page', async () => {
  let fail = false;
  const { controller, sent, c } = make(
    defaultRoutes({
      '/api/views/analytics': (url, opts) => {
        const context = contextOf(opts);
        if (fail) return { status: 500, body: { error: 'Analytics read failed.' } };
        return { status: 200, body: answerFor({ page: context.page || {} }) };
      },
    })
  );
  controller.show();
  await flushFakeResponses();
  fail = true;
  controller.act('analytics-provider', 'codex');
  await flushFakeResponses();
  const fresh = JSON.parse(last(sent, 'analytics-fresh'));
  assert.equal(fresh.failed, true);
  assert.match(fresh.note, /^Couldn't update · data from /);
  assert.ok(last(sent, 'analytics'), 'the numbers stay on screen');
});

test('offline says so; the numbers stay', async () => {
  let off = false;
  const { controller, sent } = make(
    defaultRoutes({
      '/api/views/analytics': (url, opts) => {
        const context = contextOf(opts);
        return off ? 'offline' : { status: 200, body: answerFor({ page: context.page || {} }) };
      },
    })
  );
  controller.show();
  await flushFakeResponses();
  off = true;
  controller.act('analytics-provider', 'codex');
  await flushFakeResponses();
  const fresh = JSON.parse(last(sent, 'analytics-fresh'));
  assert.match(fresh.note, /^Offline · data from /);
});

test('the 15-second tick rewrites the relative read word from the served instant, without a request', async () => {
  const { controller, server, sent, c } = make();
  controller.show();
  await flushFakeResponses();
  // the served head says "read"; the frame words it from facts.readAt (9 s old at this clock)
  assert.equal(JSON.parse(last(sent, 'analytics-head')).read, 'just now');
  const n = server.raw.length;
  await c.run(HEAD_EVERY_MS);
  assert.equal(server.raw.length, n, 'an idle tab sends nothing');
  assert.equal(JSON.parse(last(sent, 'analytics-head')).read, '24s ago');
});

test('saved answers are drawn at once on the next visit, said to be older, while the read runs', async () => {
  const store = storage();
  const routes = defaultRoutes();
  const first = make(routes, { storage: store });
  first.controller.show();
  await flushFakeResponses();
  first.controller.hide();
  const kept = JSON.parse(store.getItem('aac.analytics.saved.v1'));
  assert.equal(kept.v, 2);
  assert.ok(kept.views['7d'].view.version === 7, 'the view is kept beside its facts');
  assert.ok(kept.views['7d'].facts.updatedAt);
  // the next visit draws it before any answer
  const second = make(routes, { storage: store });
  second.controller.show();
  assert.ok(second.sent.some(([k]) => k === 'analytics'), 'drawn from the kept answer at once');
  const fresh = JSON.parse(last(second.sent, 'analytics-fresh'));
  assert.equal(fresh.stale, true);
  assert.match(fresh.note, /Updating · data from /);
  await flushFakeResponses();
  assert.equal(JSON.parse(last(second.sent, 'analytics-fresh')).stale, false, 'the read settles it');
});

test('a 401 ends the session: no further reads are sent', async () => {
  const { controller, server, ended } = make(
    defaultRoutes({
      '/api/views/analytics': () => ({ status: 401, body: { error: 'Authentication required', code: 'auth_required' } }),
    })
  );
  controller.show();
  await flushFakeResponses();
  assert.deepEqual(ended(), [null]);
  const n = server.calls.length;
  await flushFakeResponses();
  controller.act('analytics-provider', 'codex');
  await flushFakeResponses();
  assert.equal(server.calls.length, n);
});

test('stopped, it sends nothing more', async () => {
  const { controller, server } = make();
  controller.show();
  await flushFakeResponses();
  const n = server.calls.length;
  controller.stop();
  await flushFakeResponses();
  assert.equal(server.calls.length, n);
});

test('a dashboard change while the tab is away is composed when it comes back', async () => {
  const { controller, c, server } = make();
  controller.show();
  await flushFakeResponses();
  controller.hide();
  const n = server.calls.length;
  controller.dashboardChanged();
  await c.run(250);
  assert.equal(
    server.calls.length > n,
    true,
    'the dashboard is read while away'
  );
  const m = server.calls.length;
  controller.show();
  await flushFakeResponses();
  assert.ok(server.calls.length > m, 'the view is composed again for the new dashboard');
});

test('the page rules: ranges, coverage and the query for a key', () => {
  const page = createAnalyticsPage();
  assert.equal(apiRangeFor(page, NOW), '7d');
  page.range = 'month';
  assert.ok(['24h', '7d', '30d', 'month'].includes(apiRangeFor(page, NOW)));
  assert.deepEqual(apiQueryFor('custom:2026-11-01:2026-11-19'), { range: 'custom', from: '2026-11-01', to: '2026-11-19' });
  assert.deepEqual(apiQueryFor('7d'), { range: '7d' });
  const answer = { facts: { key: '7d', rangeFrom: NOW - 7 * D, resolution: 'hour' } };
  page.range = '7d';
  assert.equal(analyticsCovers(answer, page, NOW), true);
  page.range = '30d';
  assert.equal(analyticsCovers(answer, page, NOW), false);
  page.range = 'all';
  assert.equal(analyticsCovers(answer, page, NOW), false);
  page.range = '7d';
  assert.equal(analyticsCovers({ facts: { key: '7d', rangeFrom: NOW - 7 * D, resolution: 'day' } }, page, NOW), false);
  // an action refuses what is not the page's
  assert.deepEqual(applyAnalyticsAction(page, 'analytics-heat', 'wat'), {});
  assert.equal(applyAnalyticsLayout(page, 'trend,0,0'), false);
  applyAnalyticsLayout(page, 'trend,800,300');
  assert.deepEqual(page.sizes.trend, { w: 800, h: 300 });
});

test('installFrameAnalytics stops a previous install and keeps the e2e view', async () => {
  const listeners = [];
  const win = {
    location: { search: '?e2e' },
    navigator: { userAgent: 'Mozilla/5.0 Chrome/158' },
    matchMedia: () => ({ matches: false }),
    document: { visibilityState: 'visible', addEventListener: () => {}, removeEventListener: () => {} },
    addEventListener: (type, fn) => listeners.push([type, fn]),
    dispatchEvent: (event) => listeners.filter(([t]) => t === 'aac-analytics').forEach(([, fn]) => fn(event)),
    CustomEvent: class { constructor(type, init) { this.type = type; this.detail = init.detail; } },
    fetch: async () => ({ ok: true, status: 204, headers: new Headers(), json: async () => null }),
  };
  const first = installFrameAnalytics(win);
  const second = installFrameAnalytics(win);
  assert.equal(second.id, first.id + 1);
  assert.equal(first.state().stopped, true);
  second.stop();
});

// M4: the view must be composed with the dashboard read beside it. The fake composer below draws one
// quota row per account the dashboard it was sent leaves visible (the server's own hidden rules:
// `accounts[].hidden`, `settings.hiddenProviders`, `settings.hiddenAccountIds`).
const fixtureDashboard = (ids, { hiddenIds = [], hiddenProviders = [] } = {}) => ({
  schemaVersion: 1,
  updatedAt: new Date(NOW - 60_000).toISOString(),
  accounts: ids.map((id) => ({ id, provider: 'codex', label: id, status: 'ok', windows: [] })),
  settings: { refreshIntervalSeconds: 120, hiddenProviders, hiddenAccountIds: hiddenIds },
});
const visibleIdsOf = (d) => {
  if (!d || !Array.isArray(d.accounts)) return [];
  const providers = new Set(d.settings?.hiddenProviders || []);
  const ids = new Set(d.settings?.hiddenAccountIds || []);
  return d.accounts.filter((a) => a?.hidden !== true && !providers.has(a?.provider) && !ids.has(a?.id)).map((a) => a.id);
};
const composingRoutes = (getDashboard) => defaultRoutes({
  // a fresh object per read, as a parsed answer is
  '/api/accounts/dashboard': () => ({ status: 200, body: JSON.parse(JSON.stringify(getDashboard())) }),
  '/api/views/analytics': (url, opts) => {
    const context = contextOf(opts);
    const ids = visibleIdsOf(context.dashboard);
    const body = answerFor({ page: context.page || {}, facts: { key: url.searchParams.get('range') || '7d', accountIds: ids } });
    body.view.quota = { groups: ids.length ? [{ provider: 'codex', rows: ids.map((id) => ({ id })) }] : [] };
    return { status: 200, body };
  },
});
const quotaRowIds = (sent) => (JSON.parse(last(sent, 'analytics'))?.quota?.groups || []).flatMap((g) => g.rows.map((r) => r.id));
const viewCalls = (server) => server.calls.filter((p) => p.startsWith('/api/views/analytics')).length;

test('the refresh interval composes with the dashboard it just read (M4)', async () => {
  const ids = ['fixture-1', 'fixture-2', 'fixture-3'];
  let current = fixtureDashboard(ids);
  const { controller, server, sent, c } = make(composingRoutes(() => current));
  controller.show();
  await flushFakeResponses();
  assert.deepEqual(quotaRowIds(sent), ids, 'three visible accounts at first');
  // one account is hidden elsewhere; the next dashboard read knows
  current = fixtureDashboard(ids, { hiddenIds: ['fixture-2'] });
  await c.run(120_000); // the visible tab's refresh interval (120 s, from the dashboard settings)
  await flushFakeResponses();
  assert.deepEqual(quotaRowIds(sent), ['fixture-1', 'fixture-3'], 'the interval composition uses the dashboard read beside it');
  const context = contextOf(server.raw.filter((x) => x.path.startsWith('/api/views/analytics')).at(-1));
  assert.deepEqual(visibleIdsOf(context.dashboard), ['fixture-1', 'fixture-3'], 'the composer was sent the new dashboard');
  controller.stop();
});

test('a fast return to the tab recomposes when the dashboard read hides an account (M4)', async () => {
  const ids = ['fixture-1', 'fixture-2', 'fixture-3'];
  let current = fixtureDashboard(ids);
  const { controller, server, sent } = make(composingRoutes(() => current));
  controller.show();
  await flushFakeResponses();
  assert.deepEqual(quotaRowIds(sent), ids);
  controller.hide();
  current = fixtureDashboard(ids, { hiddenIds: ['fixture-2'] });
  const before = viewCalls(server);
  controller.show(); // the held answer is fresh: the fast return reads the dashboard first
  await flushFakeResponses();
  await flushFakeResponses();
  assert.ok(viewCalls(server) > before, 'the view is composed again, not redrawn as it was');
  assert.deepEqual(quotaRowIds(sent), ['fixture-1', 'fixture-3']);
  controller.stop();
});

test('a fast return with the same dashboard redraws without composing again (M4 guard)', async () => {
  const ids = ['fixture-1', 'fixture-2', 'fixture-3'];
  const current = fixtureDashboard(ids);
  const { controller, server, sent } = make(composingRoutes(() => current));
  controller.show();
  await flushFakeResponses();
  controller.hide();
  const before = viewCalls(server);
  controller.show();
  await flushFakeResponses();
  assert.equal(viewCalls(server), before, 'nothing changed: nothing to recompose');
  assert.deepEqual(quotaRowIds(sent), ids);
  controller.stop();
});

// Neon L2: a refresh superseded while its dashboard read is in flight must not still send its
// (discarded) view request once that read lands; the generation check ran only after it.
test('a refresh superseded during its dashboard read sends no view request (Neon L2)', async () => {
  let releaseFirst;
  let dashCalls = 0;
  const routes = defaultRoutes({
    '/api/accounts/dashboard': () => {
      dashCalls++;
      if (dashCalls === 1) {
        return new Promise((resolve) => { releaseFirst = () => resolve({ status: 200, body: dashboard() }); });
      }
      return { status: 200, body: dashboard() };
    },
  });
  const { controller, server, sent } = make(routes);
  controller.show(); // the first refresh waits on the held dashboard read
  await flushFakeResponses();
  controller.act('analytics-refresh'); // the second refresh supersedes it and completes
  await flushFakeResponses();
  await flushFakeResponses();
  assert.equal(viewCalls(server), 1, 'the second refresh read the view once');
  releaseFirst(); // the first refresh's dashboard read lands, a generation late
  await flushFakeResponses();
  await flushFakeResponses();
  assert.equal(viewCalls(server), 1, 'the superseded refresh sent no discarded view request');
  assert.deepEqual(JSON.parse(last(sent, 'analytics-loading')), { loading: false, error: '' });
  assert.equal(controller.state().hasPayload, true);
  controller.stop();
});

// Neon L2: enter()'s own dashboard read is the one the recomposition composes with, so the
// refresh it then starts must not read the dashboard a second time.
test('a fast return recomposes with the dashboard enter just read, read once (Neon L2)', async () => {
  const ids = ['fixture-1', 'fixture-2', 'fixture-3'];
  let current = fixtureDashboard(ids);
  const { controller, server, sent } = make(composingRoutes(() => current));
  const dashCalls = () => server.calls.filter((p) => p.startsWith('/api/accounts/dashboard')).length;
  controller.show();
  await flushFakeResponses();
  assert.deepEqual(quotaRowIds(sent), ids);
  controller.hide();
  current = fixtureDashboard(ids, { hiddenIds: ['fixture-2'] });
  const dashBefore = dashCalls();
  const viewBefore = viewCalls(server);
  controller.show();
  await flushFakeResponses();
  await flushFakeResponses();
  assert.equal(dashCalls() - dashBefore, 1, 'enter reads the dashboard once for the recomposition');
  assert.equal(viewCalls(server) - viewBefore, 1, 'the view is composed again once');
  assert.deepEqual(quotaRowIds(sent), ['fixture-1', 'fixture-3']);
  controller.stop();
});

// R25 L2: the superseded refresh's early return cleared `fetching` even though the newer
// refresh owns it. With a kept (restored) answer on screen, the strip's Updating comes from
// `restored && fetching`, so a tick in that window dropped Updating while the newer read was
// still out. The stale return may clear the flag only when its own generation still owns it.
test('a superseded refresh leaves the newer refreshs fetching flag alone (R25 L2)', async () => {
  const store = storage();
  const seed = make(defaultRoutes(), { storage: store });
  seed.controller.show();
  await flushFakeResponses();
  seed.controller.hide(); // the answer is kept for the next visit
  seed.controller.stop();

  let releaseDash;
  let releaseView;
  let dashCalls = 0;
  let viewCallsHeld = 0;
  const routes = defaultRoutes({
    '/api/accounts/dashboard': () => {
      dashCalls++;
      if (dashCalls === 1) {
        return new Promise((resolve) => { releaseDash = () => resolve({ status: 200, body: dashboard() }); });
      }
      return { status: 200, body: dashboard() };
    },
    '/api/views/analytics': () => {
      viewCallsHeld++;
      if (viewCallsHeld === 1) {
        return new Promise((resolve) => { releaseView = () => resolve({ status: 200, body: answerFor({}) }); });
      }
      return { status: 200, body: answerFor({}) };
    },
  });
  const { controller, sent, c } = make(routes, { storage: store });
  controller.show(); // draws the kept answer; its refresh waits on the held dashboard read
  await flushFakeResponses();
  controller.act('analytics-refresh'); // supersedes it; its own view read is still out below
  await flushFakeResponses();
  await flushFakeResponses();
  releaseDash(); // the first refresh's dashboard read lands, a generation late
  await flushFakeResponses();
  await c.run(HEAD_EVERY_MS); // the 15 s tick rewrites the strip from the flags as they stand
  const fresh = JSON.parse(last(sent, 'analytics-fresh'));
  assert.equal(fresh.updating, true, 'Updating stays while the newer read is out');
  releaseView();
  await flushFakeResponses();
  await flushFakeResponses();
  assert.deepEqual(JSON.parse(last(sent, 'analytics-loading')), { loading: false, error: '' });
  assert.equal(controller.state().hasPayload, true);
  controller.stop();
});
