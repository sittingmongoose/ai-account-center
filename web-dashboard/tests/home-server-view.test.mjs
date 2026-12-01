// D7: Home drawn from the server's view (GET /api/views/home, aac-views::home). The page composes no Home: it asks
// for the view once a dashboard answer offers it (`server.views`), draws that answer's view once, draws the server's
// own reason when the answer has no view and names one, and keeps its preparing state when there is nothing to draw.
// Synthetic data only; controller proof, not visual QA (the browser kit's Home checks run the refusal edges).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { installWasmSeam } from './wasm-seam-stub.mjs';

// The controller reads the frame's commands and page actions through the seam (`leptos/src/page_actions.rs`).
installWasmSeam();
import { fixtureServer, loadController, flush, sameView } from './fixtures/frame-dashboard-fixture.mjs';
import { dashboardViewModel } from '../public/view-model.mjs';
import { setDisplayTimeZone, getDisplayTimeZone } from '../public/time-format.mjs';

const MARK = 'drawn from the server view';
const REFUSAL = 'Home cannot be shown: this browser\'s number or date formats could not be proven. Refresh to try again.';
const NO_OFFER = 'Home needs the server\'s account view, and this server does not offer it. Reload the app.';
const markedView = () => ({
  version: 3,
  sections: [],
  cards: [],
  registry: [],
  chrome: { statusLead: MARK, statusStrong: '', statusMore: '', statusTip: '', refreshing: false, username: '', host: '' },
});

/**
 * The fixture server, offering Home from `/api/views/home` when `offer` is on. `home(reply)` shapes each answer of
 * that route: the reply GET /api/views/home would give ({schemaVersion, dashboard, profiles, antigravity, view}).
 */
function offering({ offer = true, home = (reply) => ({ payload: reply }), over = {} } = {}) {
  const { s, server: base } = fixtureServer(over);
  const asked = [];
  const dashboard = async (method, path) => {
    const answer = await base(method, path);
    if (offer && answer.payload?.schemaVersion === 1)
      answer.payload.server = { version: '0.0.0-test', commit: null, views: ['home'] };
    return answer;
  };
  const server = async (method, path, body) => {
    if (method === 'GET' && path.startsWith('/api/accounts/dashboard?')) return dashboard(method, path);
    if (method === 'GET' && path.startsWith('/api/views/home?')) {
      asked.push(path);
      // the switch off: the route is not offered, and the server answers as for any unknown endpoint
      if (!offer) return { status: 404, payload: { error: 'API endpoint was not found.' } };
      const answer = await dashboard('GET', path.replace('/api/views/home?', '/api/accounts/dashboard?'));
      if (answer.status && answer.status !== 200) return answer;
      const profiles = (await base('GET', '/api/claude/desktop-profiles')).payload.profiles;
      return home({ schemaVersion: 1, dashboard: answer.payload, profiles, antigravity: null, view: markedView() });
    }
    return base(method, path, body);
  };
  return { s, server, asked };
}

/** The JSON Home was last given ('' is the preparing state; never a page-composed view). */
const drawn = (ctl) => ctl.last('dashboard') ?? '';
/** Loads finish by telling Home something (a view, a reason, or the preparing state): wait for that one push. */
async function settle(ctl) {
  for (let i = 0; i < 200; i++) {
    if (ctl.last('dashboard') !== undefined || ctl.last('home-refusal') !== undefined) return;
    await flush(1);
  }
}

const homeReads = (ctl) => ctl.calls.filter((c) => c.path.startsWith('/api/views/home?')).length;
const threeReads = (ctl) => ctl.calls.filter((c) => c.path.startsWith('/api/accounts/dashboard?')).length;

test('switch off: the dashboard offers nothing, nothing is asked, and Home says so in one line', async () => {
  const { server } = offering({ offer: false });
  const ctl = await loadController(server);
  try {
    await settle(ctl);
    await ctl.command('refresh');
    await ctl.command('refresh');
    assert.equal(homeReads(ctl), 0);
    assert.equal(threeReads(ctl), 3);
    assert.equal(drawn(ctl), '', 'no view, and none composed');
    assert.equal(ctl.last('home-refusal'), NO_OFFER);
  } finally { ctl.c.stop(); }
});

test('switch on: the first answer\'s offer reads the view at once, and the 60 s tick never composes one', async () => {
  const { server } = offering();
  const ctl = await loadController(server);
  try {
    // the first read cannot know the offer: its three answers teach it, and the view is read at once for that data
    await settle(ctl);
    assert.equal(homeReads(ctl), 1, 'one read, right after the answer that offered it');
    assert.equal(JSON.parse(drawn(ctl)).chrome.statusLead, MARK, 'the server view is drawn as it came');
    // the page context travels as one URI-encoded JSON header; the server reads only these keys
    const sent = ctl.headers.findLast((h) => h.path.startsWith('/api/views/home?')).headers['X-AAC-Home-Context'];
    assert.match(sent, /^[\x21-\x7e]+$/, 'ASCII on the wire');
    const context = JSON.parse(decodeURIComponent(sent));
    // a JSON object's key order is not part of the header: the server reads these eight names
    assert.deepEqual(Object.keys(context).sort(), ['formatProbe', 'host', 'intervalSeconds', 'now', 'platform', 'timeZone', 'username', 'zone']);
    assert.equal(context.timeZone, 'UTC');
    assert.equal(context.platform, 'mac');
    assert.equal(context.intervalSeconds, 60);
    assert.equal(context.username, 'owner');
    assert.equal(context.formatProbe.length, 8);
    // the display zone's offsets this engine found, over whole UTC days around the page's clock (UTC: one segment)
    const day = Math.floor(context.now / 86_400_000) * 86_400_000;
    assert.deepEqual(context.zone, { from: day - 120 * 86_400_000, to: day + 400 * 86_400_000, offsets: [[day - 120 * 86_400_000, 0]] });
    // Between refreshes the redraw tick keeps the server's view: no read, no second composer, nothing pushed. start()
    // arms its four timers as one block (3 s, 30 s, 15 s, 60 s redraw) after the usage read's, so the redraw tick is
    // the 60 s entry right after the 15 s one.
    const tick = ctl.intervals[ctl.intervals.findIndex((i) => i.ms === 15_000) + 1];
    assert.equal(tick?.ms, 60_000, 'the redraw tick is armed');
    const before = ctl.emitted.length;
    tick.fn();
    await flush();
    assert.equal(ctl.emitted.length, before, 'nothing is pushed: the view the server proved still stands');
    assert.equal(JSON.parse(drawn(ctl)).chrome.statusLead, MARK);
    // a Refresh is one read: the view route, nothing else for Home
    const callsBefore = ctl.calls.length;
    await ctl.command('refresh');
    const after = ctl.calls.slice(callsBefore).map((c) => c.path);
    assert.deepEqual(after.filter((p) => /dashboard|desktop-profiles\b(?!\/)|antigravity\/profiles|views\/home/.test(p)), ['/api/views/home?platform=mac&refresh=true']);
  } finally { ctl.c.stop(); }
});

test('a declined view (view null with a reason) draws the server\'s line, never a view', async () => {
  const { server } = offering({ home: (reply) => ({ payload: { ...reply, view: null, decline: REFUSAL } }) });
  const ctl = await loadController(server);
  try {
    await settle(ctl);
    await ctl.command('refresh');
    assert.equal(homeReads(ctl), 2);
    assert.equal(ctl.last('home-refusal'), REFUSAL);
    assert.equal(drawn(ctl), '', 'the page composes nothing to put under a refusal');
  } finally { ctl.c.stop(); }
});

test('an answer with no view and no reason prepares: no view, no refusal', async () => {
  const { server } = offering({ home: (reply) => ({ payload: { ...reply, view: null } }) });
  const ctl = await loadController(server);
  try {
    await settle(ctl);
    await ctl.command('refresh');
    assert.equal(drawn(ctl), '', 'the preparing state is an empty dashboard');
    assert.equal(ctl.last('home-refusal') ?? '', '', 'and no refusal either');
  } finally { ctl.c.stop(); }
});

test('the server view is drawn as sent: what aac-views proves equal is what is drawn', async () => {
  let replyView = null;
  const { server } = offering({
    home: (reply) => {
      replyView = dashboardViewModel(reply.dashboard, { now: Date.now(), profiles: reply.profiles, platform: 'mac', antigravityInventory: null, intervalSeconds: 60, username: 'owner', host: '192.0.2.10:3000' });
      return { payload: { ...reply, view: replyView } };
    },
  });
  const ctl = await loadController(server);
  try {
    await settle(ctl);
    await ctl.command('refresh');
    sameView(ctl.last('dashboard'), JSON.stringify(replyView), 'drawn as sent');
  } finally { ctl.c.stop(); }
});

for (const [label, answer] of [
  ['gone after a restart with the switch off (404)', { status: 404, payload: { code: 'not_found' } }],
  ['failed this time (500)', { status: 500, payload: { error: 'Account usage could not be read safely.' } }],
  ['refused (403)', { status: 403, payload: { code: 'device_scope' } }],
  ['an old server\'s 400', { status: 400, payload: { error: 'The page context for Home could not be read.' } }],
]) {
  test(`a server view that is ${label}: the same refresh reads the three answers, and asks again once offered`, async () => {
    let failing = true;
    const { server } = offering({ home: (reply) => (failing ? answer : { payload: reply }) });
    const ctl = await loadController(server);
    try {
      await settle(ctl);
      const toastsBefore = ctl.toasts().length;
      await ctl.command('refresh');
      assert.equal(homeReads(ctl), 2);
      assert.equal(threeReads(ctl), 3, 'the start and its offer read, then the fallback of this refresh');
      assert.equal(drawn(ctl), '', 'no view this read: the page prepares rather than compose one');
      assert.equal(ctl.toasts().length, toastsBefore, 'no failure is reported: the readings arrived');
      failing = false;
      await ctl.command('refresh');
      assert.equal(homeReads(ctl), 3, 'the fallback answer offered it again');
      assert.equal(JSON.parse(drawn(ctl)).chrome.statusLead, MARK);
    } finally { ctl.c.stop(); }
  });
}

test('a 401 from the server view ends the session as any read does; nothing is read again behind it', async () => {
  const { s, server } = offering();
  const ctl = await loadController(server);
  try {
    await settle(ctl);
    s.signedIn = false;
    const before = threeReads(ctl);
    await ctl.command('refresh');
    assert.equal(homeReads(ctl), 2);
    assert.equal(threeReads(ctl), before, 'no fallback reads after a sign-out');
    assert.ok(ctl.last('signed-out'), 'the page is signed out');
  } finally { ctl.c.stop(); }
});

test('a Claude Open in progress does not make the page compose: the server\'s view is drawn as sent', async () => {
  const { server } = offering({
    over: {
      accounts: (updated) => [
        { id: 'claude:a', provider: 'claude', email: 'a@example.test', status: 'ok', sampledAt: updated, windows: [], capabilities: { claudeProfileId: 'a', claudePlatforms: ['mac'] } },
      ],
      routes: {
        'GET /api/claude/desktop-profiles': () => ({ payload: { profiles: [{ id: 'a', name: 'A', openOperation: { id: 'op-1', state: 'copying', platform: 'mac', confirmedCount: 2, totalCount: 9 } }] } }),
      },
    },
  });
  const ctl = await loadController(server);
  try {
    await settle(ctl);
    await ctl.command('refresh');
    assert.equal(homeReads(ctl), 2);
    assert.equal(JSON.parse(drawn(ctl)).chrome.statusLead, MARK, 'the answer\'s view, with no page line added');
  } finally { ctl.c.stop(); }
});

test('a remembered offer: the first read after a reload waits for the saved zone, then asks for the server view', async () => {
  const { server } = offering();
  const stored = new Map();
  const first = await loadController(server, { stored });
  first.c.stop();
  assert.equal(stored.get('aac.homeServerView'), '1', 'the offer is remembered');
  const ctl = await loadController(server, { stored });
  try {
    const order = ctl.calls.map((c) => c.path.split('?')[0]);
    assert.equal(threeReads(ctl), 0, 'no dashboard read on the first refresh');
    assert.ok(order.indexOf('/api/accounts/preferences') < order.indexOf('/api/views/home'), 'the zone is read first');
    const context = JSON.parse(decodeURIComponent(ctl.headers.find((h) => h.path.startsWith('/api/views/home?')).headers['X-AAC-Home-Context']));
    assert.equal(context.timeZone, 'UTC', 'the saved zone, not the default');
    assert.equal(JSON.parse(drawn(ctl)).chrome.statusLead, MARK, 'the first draw is the server view');
  } finally { ctl.c.stop(); }
});

test('a remembered offer the server no longer makes (switch off): one fallback, then nothing is stored or asked', async () => {
  const { server } = offering({ offer: false });
  const stored = new Map([['aac.homeServerView', '1']]);
  const ctl = await loadController(server, { stored });
  try {
    assert.equal(homeReads(ctl), 1);
    assert.equal(threeReads(ctl), 1);
    assert.equal(stored.has('aac.homeServerView'), false);
    assert.equal(ctl.toasts().filter((t) => t.kind === 'err').length, 0);
    assert.equal(ctl.last('home-refusal'), NO_OFFER);
    await ctl.command('refresh');
    assert.equal(homeReads(ctl), 1, 'not asked again');
  } finally { ctl.c.stop(); }
});

test('a view is drawn as sent even if the display zone moves while it is read (the page does not re-prove context)', async () => {
  let release = null;
  const { server } = offering({
    home: async (reply) => {
      await new Promise((resolve) => { release = resolve; });
      return { payload: reply };
    },
  });
  const zone = getDisplayTimeZone();
  const ctl = await loadController(server);
  try {
    await settle(ctl);
    assert.ok(ctl.c.command('refresh'));
    await flush();
    assert.ok(release, 'the server view is in flight');
    setDisplayTimeZone('Asia/Kolkata');
    release();
    await flush(16);
    assert.equal(homeReads(ctl), 2);
    assert.equal(JSON.parse(drawn(ctl)).chrome.statusLead, MARK);
  } finally {
    ctl.c.stop();
    setDisplayTimeZone(zone);
  }
});
