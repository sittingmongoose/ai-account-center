// The app frame's Analytics: the frame asks the dashboard for the served view (GET /api/views/analytics, composed by
// aac-views from the answer the page reads and the page's own facts) and pushes it to the page, which draws it and
// sends its action kinds here. No view is built in this file: the page's words, blocks and paths are the server's.
// What stays here is the page state the page owns (range, provider, open/collapsed groups, compare, chart boxes),
// the read scheduling, the saved answers and the freshness strip. The tab never loads the Slint dashboard or waits
// on its bridge. Pure apart from the injected fetch, clock, timers and sinks (tests/frame-analytics.test.mjs).
//
// What it sends, through `emit(key, json)`: `analytics` (the served view; `analytics-motion` "morph" or "static" just
// before it), `analytics-head` (the header between refreshes, from the served answer), `analytics-loading`
// ({loading, error}), `analytics-fresh` ({shown, updating, stale, asOf, note, tip}: whether the numbers on screen are
// current and whether newer ones are on their way, worded for the page's updating strip) and `chrome`
// ({statusLead, statusStrong, statusMore}: the frame header's line, worded as the dashboard words it).
// `signedOut(reason)` says a read found the session gone.
//
// The last answers are kept in this browser (`storage`, ANALYTICS_SAVED_KEY, cleared at sign-out), the served view
// beside the facts it was drawn with, so the next visit draws them at once, said to be older ("Updating · showing data
// from 2 min ago"), while the read for current numbers runs. With nothing kept, nothing is sent until the first
// answer but `analytics-loading`: the page shows its loading state, never zeros.
import { displayZoneName, getDisplayTimeZone, setDisplayTimeZone, zonedAddDays, zonedDayStart, zonedMonthStart, zonedParts, homeFormatProbe, analyticsZoneFacts } from './time-format.mjs';
import computers from './computers.json' with { type: 'json' };

/** The Analytics answers this browser keeps (session/words.rs ANALYTICS_SAVED_KEY; the frame forgets them at sign-out). */
const ANALYTICS_SAVED_KEY = 'aac.analytics.saved.v1';
/** The last time the server accepted this session (session/words.rs SEEN_KEY): a session ends after its lifetime without use. */
const rememberSeen = (storage, at) => { try { storage?.setItem('aac-session-seen-at', String(at)); } catch {} };

/** The header and the chrome line are worded again this often while the page is shown (bridge.js does the same). */
export const HEAD_EVERY_MS = 15_000;
/** The dashboard's refresh interval until its settings say otherwise. */
export const DEFAULT_INTERVAL_SECONDS = 60;
/** A burst of dashboard changes elsewhere in the frame is read once, this long after the last. */
export const SIDE_SETTLE_MS = 250;
/** A chart box the page reported is composed once, this long after the last box of a resize. */
export const LAYOUT_SETTLE_MS = 150;
/** The kept answers are written at most this often (and when the page leaves the screen). */
export const SAVE_EVERY_MS = 30_000;
/** Kept answers older than this are not drawn. */
export const SAVED_MAX_AGE_MS = 7 * 24 * 3_600_000;
/** What this browser keeps at most, in characters (localStorage holds about 5 million per site). */
export const SAVED_MAX_CHARS = 2_500_000;
/** The served view's version this frame draws (ANALYTICS_VIEW_VERSION). */
export const ANALYTICS_VIEW_VERSION = 7;
/** A kept or served answer timed more than this ahead of this clock is from an earlier read (clocks can differ). */
export const FUTURE_SLACK_MS = 120_000;
/** A page holding an answer the server could not update reads again this soon. */
export const FAILED_RETRY_MS = 15_000;

const H = 3_600_000;
const D = 24 * H;
const finite = (value) => typeof value === 'number' && Number.isFinite(value);
/** The computer registry's labels but this computer's, in the file's order (public/computers.json, the copy the runtime embeds). */
const REMOTE_NAMES = Object.fromEntries(Object.entries(computers).filter(([h]) => h !== 'ubuntu').map(([h, row]) => [h, row.label]));
/** The remote computers a scan is still waiting on, by name, in page order. */
const remoteNames = (list) => (Array.isArray(list) ? Object.keys(REMOTE_NAMES).filter((h) => list.includes(h)).map((h) => REMOTE_NAMES[h]) : []);

// ---------------------------------------------------------------- the page state (the page's own, kept here)
/** The page's range presets, in the header's order. */
export const RANGES = [['24h', '24H'], ['7d', '7D'], ['30d', '30D'], ['90d', '90D'], ['month', 'Month'], ['all', 'All']];
/** The quota providers a group may be collapsed for (the table's order). */
export const QUOTA_PROVIDERS = [
  'claude', 'codex', 'antigravity', 'cursor', 'muse', 'kimi-code', 'qwen', 'zai', 'opencode-go', 'mistral',
];

/** The page state (version 3): every number and label is computed by the server from the answer with it. */
export function createAnalyticsPage() {
  return {
    range: '7d', from: null, to: null, prov: 'all', split: false, cache: false, donut: 'tokens', heat: 'cost', cbmSort: 'cost',
    // donutOpen: the donut legend groups that are open (_other: the models under 1%; _undrawn: by cost, no arc)
    open: new Set(), compare: new Set(), collapsed: new Set(), donutOpen: new Set(),
    // chart boxes reported by the page's layout (analytics-layout): the charts are laid out in these pixels
    sizes: { trend: null, daily: null, heat: null, focus: null },
  };
}

const isoDay = (t) => { const d = zonedParts(t); return `${d.year}-${String(d.month).padStart(2, '0')}-${String(d.day).padStart(2, '0')}`; };
/** `YYYY-MM-DD` of a local day back to the local instant that starts it (the custom-range action carries days). */
export function parseIsoDay(value) {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(String(value || ''));
  if (!m) return NaN;
  const guess = Date.UTC(Number(m[1]), Number(m[2]) - 1, Number(m[3]), 12);
  const d = new Date(guess);
  if (d.getUTCFullYear() !== Number(m[1]) || d.getUTCMonth() !== Number(m[2]) - 1 || d.getUTCDate() !== Number(m[3])) return NaN;
  const start = zonedDayStart(guess);
  const p = zonedParts(start);
  const delta = Date.UTC(p.year, p.month - 1, p.day) - Date.UTC(Number(m[1]), Number(m[2]) - 1, Number(m[3]));
  return zonedAddDays(start, -Math.round(delta / D));
}
const addDays = (t, n) => zonedAddDays(t, n);
const dayStart = (t) => zonedDayStart(t);

/** The answer key the page's state needs: an owner preset covering the range, or the custom days. */
export function apiRangeFor(state, now = Date.now()) {
  const range = state?.range;
  if (range === '24h' || range === '7d' || range === '30d' || range === '90d' || range === 'all') return range;
  if (range === 'month') {
    const start = zonedMonthStart(now);
    if (start >= now - D) return '24h';
    if (start >= now - 7 * D) return '7d';
    if (start >= now - 30 * D) return '30d';
    return 'month';
  }
  if (range === 'custom' && finite(state.from)) {
    if (state.from >= now - 30 * D + H) return state.from >= now - D ? '24h' : state.from >= now - 7 * D ? '7d' : '30d';
    return `custom:${isoDay(state.from)}:${isoDay(Math.max(state.from, (finite(state.to) ? state.to : now) - 1))}`;
  }
  return '30d';
}
/** The query parameters for an answer key (apiRangeFor). */
export function apiQueryFor(key) {
  const m = /^custom:(\d{4}-\d{2}-\d{2}):(\d{4}-\d{2}-\d{2})$/.exec(String(key));
  return m ? { range: 'custom', from: m[1], to: m[2] } : { range: String(key) };
}

/** True when the answer in hand already holds the hours of the page range (no read is needed to draw it). */
export function analyticsCovers(answer, page, now = Date.now()) {
  const from = answer?.facts?.rangeFrom;
  if (!finite(from)) return false;
  const { range } = page;
  const key = answer?.facts?.key;
  if (range === 'all') return key === 'all';
  // a custom range longer than the last 30 days is drawn from its own answer
  const want = apiRangeFor(page, now);
  if (want.startsWith('custom:')) return key === want;
  // day rows (an answer over 92 days) cannot draw a range that needs hours
  if (answer?.facts?.resolution === 'day') return false;
  const start = range === '24h' ? now - D : range === '7d' ? now - 7 * D : range === '30d' ? now - 30 * D
    : range === '90d' ? now - 90 * D
    : range === 'month' ? zonedMonthStart(now)
    : finite(page.from) ? page.from : now - 30 * D;
  return from <= (range === 'month' ? start : start + H);
}

/**
 * How long until the page reads again while the server is still reading (0: it is settled). Once totals exist, every
 * minute; while cells only wait for the next scheduled scan, every 15 s. While a read runs with no totals yet (a
 * server that just started answers "loading" first) every 10 s - a live analytics projection costs real server CPU,
 * so the poll stays calm - except at the start: `waitedMs` (how long the page has waited for its first numbers) reads
 * again after 2 s for the first 10 s and 5 s until 30 s, since the first totals usually land within seconds of that
 * first answer. An answer the server kept from before the read (`stale`, while it computes the next) is read again on
 * the same steps; one it could not update (`refreshError`) after FAILED_RETRY_MS.
 */
export function analyticsPollDelay(answer, waitedMs = Infinity) {
  const facts = answer?.facts;
  if (facts?.stale === true && facts.refreshError) return FAILED_RETRY_MS;
  if (facts?.stale === true) return waitedMs < 10_000 ? 2000 : waitedMs < 30_000 ? 5000 : 10000;
  const act = facts?.activity;
  const busyNow = act?.status === 'loading' || act?.refreshing === true;
  const converging = act?.scanning === true;
  if (!busyNow && !converging) return 0;
  if (act?.totals) return 60000;
  if (!busyNow) return 15000;
  return waitedMs < 10_000 ? 2000 : waitedMs < 30_000 ? 5000 : 10000;
}

const toggleIn = (set, value) => { if (set.has(value)) set.delete(value); else set.add(value); };

/**
 * One of the page's own actions applied to `page`. Returns null for a kind that isn't one of them, `{}` for one refused
 * or changing nothing, `{ range: true }` when the range changed (the served view no longer holds it, so read), or
 * `{ render: 'morph' | 'static' }` when the answer on screen still holds every block it changes.
 */
export function applyAnalyticsAction(page, action, value, { known = () => false, now = Date.now(), oldest = NaN } = {}) {
  switch (action) {
    case 'analytics-range':
      if (!RANGES.some(([id]) => id === value) || page.range === value) return {};
      page.range = value; page.from = null; page.to = null;
      return { range: true };
    case 'analytics-custom': {
      const [first, last] = String(value).split(',').map(parseIsoDay);
      // the picker reaches back to the oldest stored day (the last 31 days without the history store)
      const floor = dayStart(Number.isFinite(oldest) ? Math.min(oldest, now - 31 * D) : now - 31 * D);
      if (!Number.isFinite(first) || !Number.isFinite(last) || last < first || first < floor || first > now) return {};
      page.range = 'custom'; page.from = first; page.to = addDays(last, 1);
      return { range: true };
    }
    // the picker offers All and the providers that served usage (dashboard ids, or "other")
    case 'analytics-provider':
      if (!(value === 'all' || /^[a-z][a-z0-9-]{0,39}$/.test(value)) || page.prov === value) return {};
      page.prov = value;
      return { render: 'morph' };
    case 'analytics-split': page.split = value === 'true'; return { render: 'morph' };
    case 'analytics-cache': page.cache = value === 'true'; return { render: 'morph' };
    case 'analytics-donut':
      if (!['tokens', 'cost'].includes(value)) return {};
      page.donut = value; return { render: 'static' };
    case 'analytics-cbm-sort':
      if (!['cost', 'tokens'].includes(value)) return {};
      page.cbmSort = value; return { render: 'static' };
    case 'analytics-donut-open':
      if (!['_other', '_undrawn'].includes(value)) return {};
      toggleIn(page.donutOpen, value); return { render: 'static' };
    case 'analytics-heat':
      if (!['cost', 'tokens'].includes(value)) return {};
      page.heat = value; return { render: 'static' };
    case 'analytics-focus':
    case 'analytics-compare':
      if (!known(value)) return {};
      toggleIn(action === 'analytics-focus' ? page.open : page.compare, value); return { render: 'static' };
    case 'analytics-group':
      if (!QUOTA_PROVIDERS.includes(value)) return {};
      toggleIn(page.collapsed, value); return { render: 'static' };
    default:
      return null;
  }
}

/** A chart box's size ("kind,w,h" or "heat-cell,w"): true when it changed (the view must be composed again). */
export function applyAnalyticsLayout(page, value) {
  const [kind, w, h] = String(value).split(',');
  const width = Number(w), height = Number(h);
  if (kind === 'heat-cell') {
    const prior = page.sizes.heat;
    if (!Number.isFinite(width) || width <= 0 || Math.abs((prior?.cellW || 0) - width) < 0.1) return false;
    page.sizes.heat = { ...prior, cellW: width };
    return true;
  }
  if (!(kind in page.sizes) || !Number.isFinite(width) || !Number.isFinite(height) || width <= 0) return false;
  const prior = page.sizes[kind];
  if (prior && Math.abs(prior.w - width) < 1 && Math.abs(prior.h - height) < 1) return false;
  page.sizes[kind] = { ...prior, w: width, h: height };
  return true;
}

/** The page facts the composer needs from this browser: its proven style, its wide zone window, its clock and state.
 *  The probe and the zone name are asked for in `'en-US'`: the served view's words (aac-num) are en-US whatever the
 *  browser's locale is, and the server declines any other punctuation (a de-DE browser's `-1.234,57` would be a 503). */
function viewContext(page, now) {
  const sizes = page.sizes;
  return {
    probe: homeFormatProbe('en-US'),
    zone: analyticsZoneFacts(displayTimeZone(), now),
    zoneName: displayZoneName(now),
    now,
    page: {
      range: page.range, from: page.from, to: page.to, prov: page.prov, split: page.split, cache: page.cache,
      donut: page.donut, heat: page.heat, cbmSort: page.cbmSort,
      open: [...page.open], compare: [...page.compare], collapsed: [...page.collapsed], donutOpen: [...page.donutOpen],
    },
    sizes: {
      trend: sizes.trend ? { w: sizes.trend.w, h: sizes.trend.h } : null,
      daily: sizes.daily ? { w: sizes.daily.w, h: sizes.daily.h } : null,
      heat: sizes.heat ? { w: sizes.heat.w, h: sizes.heat.h ?? 0, cellW: sizes.heat.cellW } : null,
      focus: sizes.focus ? { w: sizes.focus.w, h: sizes.focus.h } : null,
    },
  };
}

/** The display zone the composer's words are proven against. */
function displayTimeZone() {
  try {
    return getDisplayTimeZone();
  } catch {
    return 'America/New_York';
  }
}

/** A served answer is the version-7 model with the facts the strip reads. */
const validAnswer = (r) =>
  !!r && typeof r === 'object' && !!r.view && typeof r.view === 'object' && r.view.version === ANALYTICS_VIEW_VERSION
  && !!r.facts && typeof r.facts === 'object' && typeof r.facts.key === 'string' && typeof r.facts.updatedAt === 'string';

/** A kept answer: its facts and its view, frame and page aware. */
const validKept = (entry) =>
  !!entry && typeof entry === 'object' && !!entry.view && entry.view.version === ANALYTICS_VIEW_VERSION
  && !!entry.facts && typeof entry.facts.key === 'string' && typeof entry.facts.updatedAt === 'string';

/**
 * The dashboard inputs the composed view's rows stand on: which accounts it carries (id and provider,
 * in its order), each one's hidden flag, and the hidden providers and account ids. Readings are left
 * out: within the refresh interval a drawn answer may lag them, but it may never draw an account the
 * dashboard now hides (or miss one it now shows).
 */
const dashboardViewKey = (d) => {
  if (!d || !Array.isArray(d.accounts)) return '';
  const listed = (list) => (Array.isArray(list) ? list.filter((v) => typeof v === 'string').sort() : []);
  const word = (v) => (typeof v === 'string' ? v : '');
  return JSON.stringify([
    d.accounts.map((a) => [word(a?.id), word(a?.provider), a?.hidden === true]),
    listed(d.settings?.hiddenProviders),
    listed(d.settings?.hiddenAccountIds),
  ]);
};

/** `Date.parse`-free relative words for the strip (the page's own words are served). */
const duration = (ms) => {
  ms = Math.max(0, ms);
  const m = Math.floor(ms / 60000), h = Math.floor(m / 60), d = Math.floor(h / 24);
  if (d >= 1) return `${d}d ${h % 24}h`;
  if (h >= 1) return `${h}h ${m % 60}m`;
  if (m >= 1) return `${m}m`;
  return `${Math.max(1, Math.floor(ms / 1000))}s`;
};
const relTxt = (t, now) => (!finite(t) ? 'time unavailable' : now - t < 10_000 ? 'just now' : `${duration(now - t)} ago`);

/** The trend path's sample count: two answers glide (morph) only when their paths drew the same number of points. */
const samplesOf = (line) => (typeof line === 'string' ? line.split('L').length : 0);

/**
 * The frame's Analytics controller. `fetch`, `now()`, `setTimeout`/`clearTimeout`, `visible()` (the document is on
 * screen), `reducedMotion()` and `storage` (localStorage or null) are injected; `platform` is 'mac' or 'windows' as
 * bridge.js picks it.
 */
export function createFrameAnalytics({
  fetch: fetchImpl,
  now = () => Date.now(),
  setTimeout: later = (fn, ms) => globalThis.setTimeout(fn, ms),
  clearTimeout: cancel = (id) => globalThis.clearTimeout(id),
  platform = 'mac',
  visible = () => true,
  reducedMotion = () => false,
  emit = () => {},
  signedOut = () => {},
  onView = null,
  storage = null,
}) {
  const page = createAnalyticsPage();
  /** The served answer on screen: {view, head, facts}, or null before the first one. */
  let answer = null;
  let dashboard = null;
  let intervalSeconds = DEFAULT_INTERVAL_SECONDS;
  let shown = false;
  let stopped = false;
  let online = true;
  let reading = false;
  let ended = false;
  let generation = 0;
  let pollFails = 0;
  let lastSamples = null;
  let lastSize = '';
  // when the page first got an answer without numbers (a server that just started), or one the server kept from before
  // the read: its next polls come quickly
  let waitingSince = null;
  // the numbers on screen came from this browser's kept answers; no answer from the server yet
  let restored = false;
  // an analytics read is out
  let fetching = false;
  // the last analytics read failed (not offline): what it said, and for which range; null after a good one
  let readError = null;
  let readErrorRange = '';
  // a read is out for a range the answer on screen was not read for (a range change): the strip says "Updating"
  let rangeRead = false;
  // the dashboard changed while the tab was away: the composed view no longer holds its hidden accounts
  let dashboardDirty = false;
  // the dashboard inputs the answer on screen was composed with (dashboardViewKey), or null before the first one
  let answerDashboardKey = null;
  // the chart boxes the answer on screen was composed for (the page reports its boxes after it draws)
  let composedSizes = null;
  let lastSaved = -Infinity;
  const timers = { poll: 0, retry: 0, layout: 0, tick: 0, interval: 0, side: 0, save: 0 };
  const pushed = new Map();

  const clear = (name) => {
    if (timers[name]) cancel(timers[name]);
    timers[name] = 0;
  };
  const push = (key, json) => {
    if (stopped || pushed.get(key) === json) return false;
    pushed.set(key, json);
    emit(key, json);
    return true;
  };

  // The controller's lifetime (G5 post-landing fix, as frame-dashboard.mjs): it stays in the window after its page has
  // gone, so once stopped it sends no read (the browser would send it with the next session's cookie), aborts what is in
  // flight and acts on no late answer. Its own 401 ends the session the same way: the reads fence that latch too, and
  // it aborts the lifetime at once, before its owner's stop() (Sol L3, g5stop-R1-L2).
  const lifetime = typeof AbortController === 'function' ? new AbortController() : null;
  const gone = () => stopped || ended;
  const dropped = () => Object.assign(new Error('This page has signed out.'), { dropped: true, status: 0, payload: null });

  /** One GET, as bridge.js's sendNow: the payload, or a thrown error with status and payload (`network` offline). */
  async function read(path, headers = undefined) {
    if (gone()) throw dropped();
    let response;
    try {
      response = await fetchImpl(path, { credentials: 'same-origin', ...(headers ? { headers } : {}), ...(lifetime ? { signal: lifetime.signal } : {}) });
    } catch (cause) {
      if (gone()) throw dropped();
      online = false;
      throw Object.assign(new Error('The dashboard did not answer.'), { network: true, status: 0, payload: null, cause });
    }
    if (gone()) throw dropped();
    online = true;
    const body = response.status === 204 ? null : await response.json().catch(() => null);
    if (gone()) throw dropped();
    if (!response.ok) {
      // a 401 about the session ends it (signed out elsewhere, a password change); the frame's sign-in says why
      const code = body?.code;
      if (response.status === 401 && !stopped && !ended && (!code || code === 'auth_required' || code === 'session_revoked')) {
        ended = true;
        lifetime?.abort();
        signedOut(code === 'session_revoked' ? 'revoked' : undefined);
      }
      const retryAfter = response.headers?.get('Retry-After');
      throw Object.assign(new Error(body?.error || `Request failed (${response.status}).`), { status: response.status, payload: body, retryAfter });
    }
    // the server accepted the session just now (bridge.js does the same): a later sign-out within its lifetime ended
    // early, and the frame's sign-in words it so (session/words.rs ended_reason)
    rememberSeen(storage, now());
    return body;
  }

  /**
   * What the page reads beside the analytics: the dashboard (hidden accounts and providers, the refresh interval and
   * the chrome line) and the display time zone.
   * A failed read keeps what was read before. `announce`: a real refresh (the refresh interval, Refresh), which the
   * header says ("Refreshing", as bridge.js says it); the first read and a return to the tab say nothing.
   */
  async function readSide(force, announce = false) {
    if (announce) {
      reading = true;
      renderChrome();
    }
    const [next, prefs] = await Promise.all([
      read(`/api/accounts/dashboard?platform=${platform}&refresh=${force}`).catch(() => null),
      read('/api/accounts/preferences').catch(() => null),
    ]);
    reading = false;
    if (gone()) return;
    if (next?.schemaVersion === 1 && Array.isArray(next.accounts)) {
      dashboard = next;
      const seconds = next.settings?.refreshIntervalSeconds;
      if (Number.isInteger(seconds) && seconds >= 30 && seconds <= 3600) intervalSeconds = seconds;
    }
    if (prefs && typeof prefs.timeZone === 'string') {
      try {
        setDisplayTimeZone(prefs.timeZone);
      } catch {}
    }
    renderChrome();
  }

  /** The header's line is the runtime's (`dash.rs` `chromeView`), as on Home; it reads no formatter facts. */
  function chromeLine(at) {
    try {
      const json = globalThis.aacWasm?.exports?.chromeView?.(
        JSON.stringify(dashboard ?? null), JSON.stringify({ now: at, username: '', host: '' }), reading === true);
      return json ? JSON.parse(json) : null;
    } catch { return null; }
  }
  function renderChrome() {
    if (!dashboard && !reading) return;
    const chrome = chromeLine(now());
    if (!chrome) return;
    // the connection dropped: the readings stay on screen and the status line says so
    if (!online && !reading && chrome.statusLead === 'Updated') chrome.statusLead = 'Offline';
    push('chrome', JSON.stringify({ statusLead: chrome.statusLead, statusStrong: chrome.statusStrong, statusMore: chrome.statusMore }));
  }

  function loading(isLoading, error) {
    push('analytics-loading', JSON.stringify({ loading: isLoading, error }));
  }

  /**
   * Whether the numbers on screen are current, for the page's updating strip: `note` is one short line ("Updating · 3
   * of 11 tools · data from 2m ago"), `tip` the whole sentence. `stale`: the numbers predate this visit's newest answer
   * (kept in this browser, kept by the server while it computes the next one, or timed ahead of this clock);
   * `updating`: newer ones are on their way; `failed`: the last read, or the server's last computation, failed, so
   * nothing newer is on its way and the strip says so instead of "Updating" (one message, never both).
   */
  function renderFresh() {
    if (!answer || stopped) return;
    const facts = answer.facts || {};
    const t = now();
    const asOf = finite(facts.asOf) ? facts.asOf : null;
    // a time ahead of this clock (a clock stepped back on either side): from an earlier read, never "a moment ago"
    const ahead = asOf !== null && asOf - t > FUTURE_SLACK_MS;
    const ago = asOf === null || ahead ? 'an earlier read' : t - asOf < 10_000 ? 'a moment ago' : relTxt(asOf, t);
    const failure = readError ?? (typeof facts.refreshError === 'string' && facts.refreshError ? facts.refreshError : null);
    const stale = restored || facts.stale === true || ahead || failure !== null || !online;
    // a kept answer's own scan flags say nothing about now; only the read under way does
    const act = restored ? {} : facts.activity || {};
    const scanning = restored ? [] : (Array.isArray(facts.scanning) ? facts.scanning : []);
    const collecting = !restored && (facts.refreshing === true || act.refreshing === true || act.status === 'loading' || scanning.length > 0);
    const updating = online && failure === null && ((restored && fetching) || rangeRead || (facts.stale === true && facts.refreshing !== false) || collecting);
    const remote = restored ? [] : remoteNames(facts.refreshingRemote);
    const tools = scanning.length
      ? `${scanning.reduce((n, p) => n + (p.done || 0), 0)} of ${scanning.reduce((n, p) => n + (p.total || 0), 0)} tools`
      : remote.length ? remote.join(', ') : '';
    const from = `data from ${ago}`;
    const shownFrom = ahead || asOf === null ? 'from an earlier read' : `from ${ago}`;
    let note = '';
    let tip = '';
    if (failure !== null) {
      note = `Couldn't update · ${from}`;
      tip = `Couldn't update: ${failure} The numbers shown are ${shownFrom}.`;
    } else if (!online) {
      note = `Offline · ${from}`;
      tip = `The dashboard did not answer. The numbers shown are ${shownFrom}.`;
    } else if (updating) {
      note = ['Updating', tools, stale ? from : ''].filter(Boolean).join(' · ');
      const scan = restored ? '' : (answer.head?.updateNote || '');
      tip = [stale ? `Updating. The numbers shown are ${shownFrom}; newer ones are on their way.` : 'Updating: new log lines are being read.', scan].filter(Boolean).join(' ');
    } else if (stale) {
      note = `Data from ${ago} · not updated`;
      tip = `The numbers shown are ${shownFrom} and are not being updated.`;
    }
    push('analytics-fresh', JSON.stringify({ shown: note !== '', updating, stale, failed: failure !== null, asOf, note, tip }));
  }

  /** The kept answer for the page's range, drawn at once on a visit with nothing read yet. */
  function restore() {
    if (answer || !storage) return false;
    let kept = null;
    try {
      kept = JSON.parse(storage.getItem(ANALYTICS_SAVED_KEY) || 'null');
    } catch {
      return false;
    }
    if (!kept || kept.v !== 2 || kept.platform !== platform || !kept.views || typeof kept.views !== 'object') return false;
    const candidate = kept.views[apiRangeFor(page, now())];
    if (!validKept(candidate)) return false;
    const at = candidate.facts.asOf;
    if (!finite(at) || now() - at > SAVED_MAX_AGE_MS || at - now() > 60_000) return false;
    answer = candidate;
    restored = true;
    // the account list it was drawn with (hidden accounts stay hidden) until the dashboard is read
    if (!dashboard && kept.dashboard?.schemaVersion === 1 && Array.isArray(kept.dashboard.accounts)) {
      dashboard = kept.dashboard;
    }
    return true;
  }

  /** Keeps the newest answer (at most every SAVE_EVERY_MS; `force` when the page leaves the screen). */
  function save(force = false) {
    if (!storage || !answer || restored || stopped || ended) return;
    const wait = lastSaved + SAVE_EVERY_MS - now();
    if (!force && wait > 0) {
      if (!timers.save) timers.save = later(() => { timers.save = 0; save(true); }, wait);
      return;
    }
    clear('save');
    const preset = answer.facts?.key;
    if (!preset) return;
    let views = { [preset]: answer };
    try {
      const kept = JSON.parse(storage.getItem(ANALYTICS_SAVED_KEY) || 'null');
      // one other range is kept beside it (the one a person switches back to)
      if (kept?.v === 2 && kept.platform === platform && kept.views && typeof kept.views === 'object') {
        const other = Object.entries(kept.views).find(([key, value]) => key !== preset && validKept(value));
        if (other) views = { [other[0]]: other[1], [preset]: answer };
      }
    } catch {}
    const extra = dashboard ? { dashboard } : {};
    let json = JSON.stringify({ v: 2, platform, views, ...extra });
    if (json.length > SAVED_MAX_CHARS) json = JSON.stringify({ v: 2, platform, views: { [preset]: answer }, ...dashboard ? { dashboard } : {} });
    if (json.length > SAVED_MAX_CHARS) return;
    try {
      storage.setItem(ANALYTICS_SAVED_KEY, json);
      lastSaved = now();
    } catch {}
  }

  /** mode 'morph' lets the page glide the usage trend from the shape on screen to the new one. */
  function render(mode = 'static') {
    if (!answer?.view || stopped) return;
    const view = answer.view;
    if (onView) onView(view);
    const json = JSON.stringify(view);
    const samples = samplesOf(view.usage?.trend?.paths?.totalLine);
    const size = `${page.sizes.trend?.w}x${page.sizes.trend?.h}`;
    if (pushed.get('analytics') !== json) {
      const morph = mode === 'morph' && !reducedMotion() && lastSamples !== null && lastSize === size && lastSamples === samples;
      push('analytics-motion', morph ? 'morph' : 'static');
      push('analytics', json);
    }
    // the answer's shape is what the page now holds, whether or not its bytes moved (the trend box may have)
    lastSamples = samples;
    lastSize = size;
    renderFresh();
    schedulePoll();
  }

  /**
   * The header line. Its words are served; only the relative "read 2m ago" moves between answers, so the tick rewrites
   * it from the served instant (`facts.readAt`) instead of a read every 15 seconds (an idle Analytics tab sends
   * nothing).
   */
  function renderHead() {
    if (!answer?.head || stopped) return;
    const at = answer.facts?.readAt;
    const read = finite(at) ? (now() - at < 10_000 ? 'just now' : relTxt(at, now())) : 'not read yet';
    push('analytics-head', JSON.stringify({ ...answer.head, read }));
  }

  /** While the server is still reading, the page reads again (analyticsPollDelay). */
  function schedulePoll() {
    clear('poll');
    if (!answer) return;
    const facts = answer.facts || {};
    if (facts.activity?.totals && facts.stale !== true) waitingSince = null;
    else if (waitingSince === null) waitingSince = now();
    const ms = analyticsPollDelay(answer, waitingSince === null ? Infinity : now() - waitingSince);
    if (!shown || ms <= 0) return;
    timers.poll = later(() => {
      timers.poll = 0;
      if (shown) void refresh(false, 'morph', { poll: true });
    }, ms);
  }

  /** The served answer for the page's state. */
  function readView(force) {
    const key = apiRangeFor(page, now());
    const query = new URLSearchParams({ platform, ...apiQueryFor(key), provider: 'all', account: 'all' });
    if (force) query.set('refresh', 'true');
    const context = viewContext(page, now());
    if (dashboard) context.dashboard = dashboard;
    return read(`/api/views/analytics?${query}`, { 'x-aac-analytics-context': encodeURIComponent(JSON.stringify(context)) }).then((r) => {
      if (r && typeof r === 'object' && typeof r.head !== 'undefined') return r;
      throw new Error('Unsupported analytics response.');
    });
  }

  /**
   * Reads the served analytics view (and beside it the dashboard). A refresh (`force`) asks every provider first, as
   * bridge.js's Refresh does, then reads the view afresh. `silent`: a background poll, which reads the view only (as
   * bridge.js's poll does) and keeps the header as it is; one failed poll keeps the page's words. `side: false` reads
   * the view only (a range change). `announce`: the header says "Refreshing" (the refresh interval, Refresh).
   */
  async function refresh(force = false, mode = 'static', { silent = false, poll = false, side = !(silent || poll), announce = force } = {}) {
    if (gone()) return;
    clear('retry');
    // `poll`: a background poll keeps the words on a single failure; `silent`: a page-state read shows no loading
    // state but says when it failed (the user asked for that view).
    const quiet = (silent || poll) && !force;
    const gen = ++generation;
    if (!quiet) loading(true, '');
    const range = apiRangeFor(page, now());
    // another range's read failed: this range's read is under way, so the strip says "Updating", not that failure
    if (!quiet && readError !== null && readErrorRange !== range) readError = null;
    const sizesAtRead = JSON.stringify(page.sizes);
    let composedWith = null;
    const analytics = () => {
      fetching = true;
      composedWith = dashboard;
      rangeRead = !quiet && !!answer && answer.facts?.key !== range;
      renderFresh();
      return readView(force).then((r) => ({ r }), (error) => ({ error })).finally(() => { fetching = false; rangeRead = false; });
    };
    // a refresh that reads the dashboard first is already after newer numbers: the strip says so from
    // the start (kept answers above all), not only once the view read itself is out
    if (force || side) {
      fetching = true;
      renderFresh();
    }
    // Superseded (or gone) while the dashboard read was in flight: this refresh's view request
    // would only be discarded by the generation check below, so it is never sent (Neon L2).
    // `fetching` is cleared only when this generation still owns it (gone, not superseded):
    // the newer refresh set it for its own read (R25 L2).
    const stale = () => gen !== generation || gone();
    const dropStale = () => { if (gen === generation) fetching = false; };
    let result;
    if (force) {
      await readSide(true, true);
      if (stale()) { dropStale(); return; }
      result = await analytics();
    } else if (side) {
      // The view is composed with the dashboard (its hidden accounts and providers), so its read lands
      // first: composing beside it would send the previous dashboard and draw its rows (M4).
      await readSide(false, announce);
      if (stale()) { dropStale(); return; }
      result = await analytics();
    } else {
      result = await analytics();
    }
    if (gen !== generation || gone()) return;
    armInterval();
    if (result.r && validAnswer(result.r)) {
      answer = result.r;
      restored = false;
      answerDashboardKey = dashboardViewKey(composedWith);
      // a dashboard read that landed while this view composed leaves the new answer already behind it
      dashboardDirty = dashboardViewKey(dashboard) !== answerDashboardKey;
      composedSizes = sizesAtRead;
      readError = null;
      renderHead();
      render(mode);
      save();
      pollFails = 0;
      loading(false, '');
      return;
    }
    const error = result.error || new Error('Unsupported analytics response.');
    // the held answer stays, now behind a dashboard read beside the failed composition
    if (answer && dashboardViewKey(dashboard) !== answerDashboardKey) dashboardDirty = true;
    render();
    const retry = error.status === 503
      && (error.payload?.code === 'analytics_unavailable' || error.payload?.code === 'analytics_view_unavailable')
      && /^\d+$/.test(error.retryAfter || '');
    if (retry && shown && visible()) {
      clear('poll');
      clear('interval');
      const delay = Math.min(3600, Math.max(1, Number(error.retryAfter))) * 1000;
      timers.retry = later(() => {
        timers.retry = 0;
        if (gen === generation && shown && visible() && !gone()) {
          void refresh(false, 'morph', { side: false });
        }
      }, delay);
    }
    if (!retry && poll && ++pollFails < 2) {
      renderFresh();
      return;
    }
    pollFails = 0;
    const message = error?.message || 'Unable to load account analytics.';
    if (!error?.network) {
      readError = message;
      readErrorRange = range;
    }
    renderFresh();
    // numbers on screen: the strip says it could not update (one message); with nothing on screen, the banner does
    loading(false, answer ? '' : message);
  }

  /**
   * The page comes on screen. A response that still covers the range and is younger than the refresh interval is drawn
   * as it is (the interval reads the next one); otherwise it is read now. Either way the dashboard beside it is read
   * again first (it is cheap), and the page is drawn once that read lands, so an account hidden or shown on another
   * tab meanwhile is never drawn the old way. Until then the page keeps the view it had.
   */
  function enter() {
    if (answer && !restored && dashboardDirty) {
      void refresh();
      return;
    }
    // a first visit with answers kept in this browser draws them at once, said to be older, while it reads
    if (!answer && restore()) {
      renderHead();
      render();
      void refresh(false, 'morph');
      return;
    }
    const age = now() - (answer?.facts?.asOf ?? NaN);
    if (answer && !restored && readError === null && answer.facts.stale !== true && finite(age) && age >= 0 && age < intervalSeconds * 1000 && analyticsCovers(answer, page, now())) {
      const gen = generation;
      void readSide(false).then(() => {
        if (gen !== generation || !shown || stopped) return;
        // the dashboard just read hides or shows accounts the held answer was not composed with:
        // compose again instead of redrawing its rows (M4), with the dashboard just read beside
        // it, so it is not read a second time (Neon L2)
        if (dashboardDirty || dashboardViewKey(dashboard) !== answerDashboardKey) {
          void refresh(false, 'static', { side: false });
          return;
        }
        render();
        renderChrome();
      });
      return;
    }
    void refresh();
  }

  /**
   * The dashboard changed elsewhere in the frame (bridge.js sent Home or Accounts a new view: an account hidden, shown
   * or removed). While this tab is away, the dashboard is read again (once for a burst) and the page is drawn with it,
   * so it is current before it comes back on screen. Nothing else is read.
   */
  function dashboardChanged() {
    if (stopped || shown || !answer) return;
    clear('side');
    timers.side = later(() => {
      timers.side = 0;
      const gen = generation;
      void readSide(false).then(() => {
        if (gen === generation && !stopped) dashboardDirty = true;
      });
    }, SIDE_SETTLE_MS);
  }

  async function changeRange() {
    const retrying = timers.retry;
    clear('retry');
    const key = apiRangeFor(page, now());
    // The served view holds one range: a different one is read, never re-drawn from the answer on screen.
    if (retrying || !answer || answer.facts?.key !== key) await refresh(false, 'morph', { side: false });
  }

  function armTick() {
    clear('tick');
    if (!shown) return;
    timers.tick = later(() => {
      timers.tick = 0;
      renderChrome();
      renderHead();
      renderFresh();
      armTick();
    }, HEAD_EVERY_MS);
  }

  /** The dashboard's refresh interval: while the page is shown and the window is on screen, read again. */
  function armInterval() {
    clear('interval');
    if (!shown) return;
    timers.interval = later(() => {
      timers.interval = 0;
      if (shown && visible()) void refresh(false, 'morph', { announce: true });
      else armInterval();
    }, intervalSeconds * 1000);
  }

  return {
    /** The Analytics tab is on screen. */
    show() {
      if (stopped || shown) return;
      shown = true;
      enter();
      armTick();
      armInterval();
    },
    /** Another tab is on screen: no reads or timers until it comes back (the newest answer is kept first). */
    hide() {
      shown = false;
      if (timers.save) save(true);
      for (const name of Object.keys(timers)) clear(name);
    },
    /** The window came back on screen (an app resumed): read now if what is shown is old. */
    resumed() {
      if (shown && !stopped) enter();
    },
    suspended() {
      clear('retry');
    },
    dashboardChanged,
    /**
     * One of the page's action kinds; false for one that isn't the page's. `done`, for a refresh, is called once its
     * reads have answered or failed (the header's Refresh stops spinning then).
     */
    act(kind, value, done) {
      if (stopped) return false;
      const text = typeof value === 'string' ? value : '';
      if (kind === 'analytics-layout') {
        if (applyAnalyticsLayout(page, text)) {
          clear('layout');
          timers.layout = later(() => {
            timers.layout = 0;
            // the charts are laid out in these pixels: the view's paths, focus charts and labels are composed for them
            if (shown && !stopped) void refresh(false, 'static', { side: false, silent: true });
          }, LAYOUT_SETTLE_MS);
        }
        return true;
      }
      if (kind === 'analytics-refresh') {
        const ran = refresh(true);
        if (typeof done === 'function') ran.then(() => finished(done), () => finished(done));
        return true;
      }
      const known = (id) => !!answer?.facts?.accountIds?.includes(id) || !!dashboard?.accounts?.some((a) => a?.id === id);
      const step = applyAnalyticsAction(page, kind, text, { known, now: now(), oldest: answer?.facts?.availableFrom });
      if (!step) return false;
      if (step.range) void changeRange();
      // Every page-state change moves the composed view (blocks, words, paths): the server composes it again.
      else if (step.render) void refresh(false, step.render, { side: false, silent: true });
      return true;
    },
    /** Signed out (the page is gone): nothing more is read or sent. */
    stop() {
      stopped = true;
      lifetime?.abort();
      generation++;
      shown = false;
      for (const name of Object.keys(timers)) clear(name);
    },
    /** For tests and the kit: the page state and what is held. */
    state() {
      return {
        range: page.range, prov: page.prov, shown, stopped, hasPayload: !!answer, intervalSeconds,
        // the chart boxes the page reported, and the ones the answer on screen was composed for (the kit waits for
        // the two to agree before it measures a chart)
        sizes: JSON.parse(JSON.stringify(page.sizes)),
        composedSizes: composedSizes ? JSON.parse(composedSizes) : null,
      };
    },
  };
}

/** Calls a caller's completion callback; its own failure is never the command's. */
function finished(done) {
  try { done(); } catch {}
}

let installs = 0;

/**
 * Starts the frame's Analytics: `window.aacFrameAnalytics` holds the calls (a previous one is stopped), and every view
 * is sent as an `aac-analytics` event whose detail is `{key, json}`; `signed-out` (json: the reason) says the session
 * ended. Each controller has its own `id` (from 1): the page that installed it drives and stops only that one
 * (leptos/src/analytics/feed.rs). With `?e2e`, `window.__aacLastAnalytics` keeps the last view (as bridge.js keeps it
 * for the kit).
 */
export function installFrameAnalytics(win = globalThis) {
  win.aacFrameAnalytics?.stop?.();
  const search = String(win.location?.search || '');
  const agent = String(win.navigator?.userAgent || '');
  const e2e = /[?&]e2e\b/.test(search);
  const headless = /HeadlessChrome/.test(agent) && !/[?&]motion\b/.test(search);
  let motion = null;
  try {
    motion = win.matchMedia('(prefers-reduced-motion: reduce)');
  } catch {}
  const send = (key, json) => {
    try {
      win.dispatchEvent(new win.CustomEvent('aac-analytics', { detail: { key, json } }));
    } catch {}
  };
  const controller = createFrameAnalytics({
    fetch: (...args) => win.fetch(...args),
    storage: (() => {
      try {
        return win.localStorage;
      } catch {
        return null;
      }
    })(),
    platform: /Windows/i.test(agent) ? 'windows' : 'mac',
    visible: () => win.document?.visibilityState !== 'hidden',
    reducedMotion: () => headless || !!motion?.matches,
    emit: send,
    signedOut: (reason) => send('signed-out', reason || ''),
    onView: e2e
      ? (view) => {
          win.__aacLastAnalytics = view;
        }
      : null,
  });
  const onVisible = () => {
    if (win.document?.visibilityState === 'visible') controller.resumed();
    else controller.suspended();
  };
  win.document?.addEventListener?.('visibilitychange', onVisible);
  const stop = controller.stop;
  controller.stop = () => {
    win.document?.removeEventListener?.('visibilitychange', onVisible);
    stop();
  };
  controller.id = ++installs;
  win.aacFrameAnalytics = controller;
  return controller;
}
