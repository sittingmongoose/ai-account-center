// The app frame's Home, Accounts & Settings and Details (G5): the frame reads the dashboard itself, as
// Analytics reads its own (frame-analytics.mjs), so no tab loads the Slint dashboard or its bridge any more. This is
// bridge.js's content-mode path moved into the top window: the same server calls, timers and guards, the same pure
// modules (view-model.mjs, claude-open.mjs, auth-view.mjs) and the same views, keys and
// action kinds as the seam (the runtime's page_actions.rs). The Accounts & Settings controller, its view and its
// action words are the runtime's (`accounts/controller/`, `accounts/view/`, `session/words.rs`); this file runs their
// effects and owns nothing of theirs. Each function names the bridge.js one it
// follows. The classic app (bridge.js) is unchanged. Pure apart from the injected fetch, storage, clock, timers and
// sinks (tests/frame-dashboard.test.mjs).
//
// What it sends, through `emit(key, json)`: `dashboard` (the served Home view, or '' while there is none),
// `home-refusal` (the served answer's own refusal line, '' when it named none), `accounts`, `accounts-strength`,
// `details` ('' = closed), `update`, `busy` ("true"/"false"), `refresh-interval`, plus `toast` ({kind, title, body,
// ms}), `chrome` ({statusLead, statusStrong, statusMore}) and `signed-out` ({state: 'expired'|'default', reason}).
// Until the first answer nothing is sent for Home but the chrome's "Refreshing": the page shows its loading state,
// never zeros. Home composes nothing here: the served view is its one source.
import { detailsViewModel, intervalLabel, parseIntervalLabel, isCatalogPending } from './view-model.mjs';
import { needToasts } from './claude-signins.mjs';
import { transportOf } from './transport.mjs';
import { pageTable } from './page-tables.mjs';
import { rememberSessionHours, rememberedSessionHours, forgetSignIn, signedInAt, rememberSeen, lastSeenAt, endedReason } from './auth-view.mjs';
import { createClaudeOpen, openProgress } from './claude-open.mjs';
import { setDisplayTimeZone, getDisplayTimeZone } from './time-format.mjs';
// The browser's own Intl facts (the served views' proof): the runtime reads them for each context it builds
// (dash.rs `homeContext`), so they stay the one copy the page formats with.
import * as pageFacts from './time-format.mjs';
import { installRow as installRowFor, isAppleMobile } from './device.mjs';

/** D7: this browser last read a dashboard answer that offered the server's Home view (GET /api/views/home). */
const HOME_VIEW_KEY = 'aac.homeServerView';
function readHomeOffer(storage) {
  try { return storage?.getItem(HOME_VIEW_KEY) === '1'; } catch { return false; }
}
/** Home draws only the server's view; a server that offers none leaves Home with this one line of the page's own. */
const NO_HOME_OFFER = 'Home needs the server\'s account view, and this server does not offer it. Reload the app.';
/** The frame's own commands (frame.rs): Refresh, Update apps and Sign out from the header. */
/** The frame's own commands (Refresh, Update apps), from the runtime (`leptos/src/page_actions.rs`). */
let frameCommands;
export function frameCommandKinds() {
  frameCommands ??= new Set(pageTable('frameCommandsJson'));
  return frameCommands;
}
/** The page actions this controller runs: the seam's allowlist without Analytics' (frame-analytics.mjs owns those). */
/**
 * The kinds a page may run, from the runtime (`leptos/src/page_actions.rs`): one list for the frame and the page, read
 * in a memoised function because a page module's body runs before the wasm instance is bound.
 */
let pageActions;
function pageActionKinds() {
  pageActions ??= new Set(pageTable('pageActionsJson'));
  return pageActions;
}
/** The dashboard's share of them: the `analytics-` kinds are the Analytics controller's. */
let dashboardActions;
export function dashboardActionKinds() {
  dashboardActions ??= new Set([...pageActionKinds()].filter((kind) => !kind.startsWith('analytics-')));
  return dashboardActions;
}

const UPDATE_JOB_ID = /^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/i;
const PROFILE_ID = /^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$/;
// A password change, Sign out other browsers and Sign out all devices give this browser a new session id (bridge.js).
const ROTATES_SESSION = new Set(['/api/auth/password', '/api/auth/sessions/revoke-others', '/api/auth/devices/revoke-all']);

/**
 * The frame's dashboard controller. Injected: `fetch`, `storage` (localStorage or null), `location` ({protocol,
 * hostname, host, origin}), `now()`, `setTimeout`/`clearTimeout`, `setInterval`/`clearInterval`, `platform` ('mac' or
 * 'windows', as bridge.js picks it), `emit(key, json)`, `copy(text)`, `open(url)`, `installRow()` (the Settings "Home
 * screen app" row), `promptInstall()` and `overlay` ({depth(), push(), consume()}: the Back entries).
 */
export function createFrameDashboard({
  fetch: fetchImpl,
  storage = null,
  location = { protocol: 'http:', hostname: '', host: '', origin: '' },
  now = () => Date.now(),
  setTimeout: later = (fn, ms) => globalThis.setTimeout(fn, ms),
  clearTimeout: cancelLater = (id) => globalThis.clearTimeout(id),
  setInterval: every = (fn, ms) => globalThis.setInterval(fn, ms),
  clearInterval: cancelEvery = (id) => globalThis.clearInterval(id),
  platform = 'mac',
  emit = () => {},
  copy = async () => false,
  open = () => {},
  installRow = () => 'hidden',
  promptInstall = async () => {},
  overlay = { depth: () => 0, push() {}, consume() {} },
}) {
  let started = false;
  let stopped = false;
  // The session this controller served is over (signed out, or ended under it); stop() follows when the page goes.
  let ended = false;
  let authenticated = false;
  let busy = false;
  // `serverData` is the dashboard response as received; `data` is the copy the pages draw from (bridge.js).
  let serverData = null;
  let data = null;
  let profiles = [];
  let antigravityInventory = null;
  // D7: the server builds Home (GET /api/views/home) when its dashboard answer says so (`server.views`); the page
  // then makes that one read, and draws the server's view while no Claude Open runs and the page's context is the one
  // the view was built for. Otherwise, or when the server declines (view null), it builds its own as before. The offer
  // is remembered (HOME_VIEW_KEY), so the first read after a reload asks too; nothing is stored while it is off.
  let homeOffered = readHomeOffer(storage);
  let serverHome = null;
  // Home draws only the served view: the JSON of the last one the server proved for the data this page holds
  // (`null`: none yet), the last answer's own refusal line ('' : none), and whether an answer has been read at all.
  let drawnHome = null;
  let homeDecline = '';
  let offerSeen = false;
  let pushedRefusal = '';
  let updateJob = null;
  let updateStatusPending = false;
  let retryPending = false;
  let updateCompletionId = null;
  let updateDoneTimer = 0;
  let refreshing = null;
  let refreshGeneration = 0;
  let accountsHintTimer = 0;
  let username = '';
  let refreshIntervalSeconds = 60;
  let refreshSettingsKnown = false;
  let usageTimer = 0;
  let openDetailsId = '';
  let currentPage = 'home';
  let onlineState = true;
  let sessionHours = rememberedSessionHours(storage);
  // GET /api/auth/check as last read: access mode, trusted local network and this connection (bridge.js authCheck)
  let authCheck = null;
  const transport = transportOf(location.protocol, location.hostname);
  const origin = typeof location.origin === 'string' ? location.origin : '';
  const host = typeof location.host === 'string' ? location.host : '';
  const intervals = [];
  const pushed = new Map();
  // Each new person-only step of the Claude sign-in renewal (a CAPTCHA, a missing mail) is raised once.
  const seenSignInNeeds = new Set();

  // The controller's lifetime (Astra max M1). The old iframe took its pending work with it when it was removed; this
  // controller stays in the window after its page has gone, so its work ends here instead: once the session is over or
  // the controller stopped, nothing it queued, awaited or scheduled reaches the network (the browser would send it with
  // the next session's cookie), draws a view, raises a toast or starts a timer. Requests in flight are aborted.
  const lifetime = typeof AbortController === 'function' ? new AbortController() : null;
  const gone = () => stopped || ended;
  const dropped = () => Object.assign(new Error('This page has signed out.'), { dropped: true, status: 0, payload: null });
  /** A timer that never fires for a controller that has gone, and is never set by one. */
  const schedule = (fn, ms) => (gone() ? 0 : later(() => { if (!gone()) fn(); }, ms));

  const view = (key, json) => { if (!gone()) emit(key, json); };
  /** Home and Accounts drew this JSON already: identical pushes change nothing (bridge.js pushModel). */
  const pushModel = (key, json) => {
    if (pushed.get(key) === json) return;
    pushed.set(key, json);
    view(key, json);
  };

  // ---------------------------------------------------------------- feedback (bridge.js setBusy, toast, failure)
  function setBusy(value) { busy = value; view('busy', value ? 'true' : 'false'); }
  function toast(kind, title, body = '', ms = 4800) {
    if (gone()) return;
    emit('toast', JSON.stringify({ kind, title, body, ms }));
  }
  function failure(message, title = 'That did not work') { toast('err', title, message, 6400); }

  // ---------------------------------------------------------------- the network (bridge.js send, sendNow)
  let inFlight = 0;
  let idleWaiters = [];
  let rotation = null;
  /** One request: { status, payload } on success; a refusal throws with its status, payload and headers. */
  async function send(path, options = {}) {
    const rotates = String(options.method || 'GET').toUpperCase() === 'POST' && ROTATES_SESSION.has(path);
    while (rotation) await rotation;
    // made, or still waiting, when the session ended: dropped before it reaches the network
    if (gone()) throw dropped();
    let release = null;
    if (rotates) {
      rotation = new Promise((resolve) => { release = resolve; });
      if (inFlight > 0) await new Promise((resolve) => idleWaiters.push(resolve));
    }
    inFlight++;
    try {
      if (gone()) throw dropped();
      return await sendNow(path, options);
    } finally {
      inFlight--;
      if (inFlight === 0) { const waiters = idleWaiters; idleWaiters = []; for (const wake of waiters) wake(); }
      if (rotates) { rotation = null; release(); }
    }
  }
  async function sendNow(path, options) {
    let response;
    try {
      response = await fetchImpl(path, { credentials: 'same-origin', ...options, ...(lifetime ? { signal: lifetime.signal } : {}), headers: { ...(options.body ? { 'Content-Type': 'application/json' } : {}), ...options.headers } });
    } catch (cause) {
      if (gone()) throw dropped();
      setOnline(false);
      throw Object.assign(new Error('The dashboard did not answer.'), { network: true, status: 0, payload: null, cause });
    }
    // an answer that lands after the session ended belongs to no one: nothing acts on it
    if (gone()) throw dropped();
    setOnline(true);
    const payload = response.status === 204 ? null : await response.json().catch(() => null);
    if (gone()) throw dropped();
    if (!response.ok) {
      // signed out from another browser (sign out other browsers, a password change, sign out all devices). A 401 that
      // is about the session ends it here; a refused password (wrong_password) is only an answer.
      const code = payload?.code;
      if (response.status === 401 && path !== '/api/auth/login' && authenticated && authCheck?.accessMode !== 'open' && (!code || code === 'auth_required' || code === 'session_revoked')) sessionEnded(code === 'session_revoked' ? 'revoked' : undefined);
      const error = new Error(payload?.error || `Request failed (${response.status}).`);
      error.status = response.status;
      error.payload = payload;
      error.headers = response.headers;
      error.retryAfter = response.headers?.get?.('Retry-After') || response.headers?.get?.('RateLimit-Reset') || '';
      throw error;
    }
    return { status: response.status, payload };
  }
  async function request(path, options = {}) { return (await send(path, options)).payload; }
  const mutation = (path, body, method = 'POST') => request(path, { method, body: JSON.stringify(body) });
  /** One request built by the controller's own routes (`accounts/routes.rs`), as it hands them over. */
  const call = (req) => send(req.path, { method: req.method, ...(req.body !== undefined ? { body: JSON.stringify(req.body) } : {}) });
  function setOnline(value) {
    const next = value !== false;
    if (next === onlineState) return;
    onlineState = next;
    // everything returns to normal on the next successful API call: the status line first
    if (next && authenticated && data) renderChrome(false);
  }

  // ---------------------------------------------------------------- Accounts & Settings (the controller in the runtime)
  // The controller moved into the runtime (`leptos/src/accounts/controller/`): it owns the page state, and every effect
  // it returns is run here — the requests through `call`, the toasts, the redraws, the timers, the clipboard, the
  // storage, the saved time zone and the trusted network's follow-up. Answers go straight back in, in order.
  let accountsQueue = Promise.resolve();
  let loggingOut = false;
  const accountsTimers = new Map();
  const accountsExports = () => globalThis.aacWasm?.exports;
  /** The page state the view reads (`accountsState`), or nothing while the runtime is not bound yet. */
  function accountsStateObject() {
    try { return JSON.parse(accountsExports()?.accountsState?.() || '{}'); } catch { return {}; }
  }
  /** Whether the controller runs this action kind (the frame's own commands are not its own). */
  function accountsHandles(action) {
    try { return JSON.parse(accountsExports()?.accountsActions?.() || '[]').includes(action); } catch { return false; }
  }
  /** Push the dashboard response the controller reads (after every read, and after a save's own answer). */
  function pushAccountsDashboard(next) {
    try { accountsExports()?.accountsDashboard?.(JSON.stringify(next ?? null)); } catch {}
  }
  /** One command: its effects, or nothing. */
  function accountsCommand(name, arg = {}) {
    try {
      const json = accountsExports()?.accountsCommand?.(name, JSON.stringify({ ...arg, now: now(), zone: getDisplayTimeZone() })) || '[]';
      return JSON.parse(json);
    } catch (error) {
      try { console.error('Accounts & Settings could not run a command.', name, error); } catch {}
      return [];
    }
  }
  function disarmAccountsTimer(provider) {
    const id = accountsTimers.get(provider);
    if (id) { cancelLater(id); accountsTimers.delete(provider); }
  }
  function armAccountsTimer(provider, ms) {
    disarmAccountsTimer(provider);
    accountsTimers.set(provider, schedule(() => { accountsTimers.delete(provider); void accountsRun('timer', { provider }); }, ms));
  }
  /** A save's own answer is newer than any dashboard read already in flight: drop that read and start a fresh one.
   * Home draws only the served view, so the save's copy is not drawn there: the controller's own refresh effect (its
   * reload, or the server's accounts-changed hint) reads Home's view again. */
  function applyAccountsData(next) {
    const reading = !!refreshing;
    refreshGeneration++;
    serverData = next; data = next; render();
    if (reading) void refresh(false, true);
  }
  /** Run one command's effects; an answer is fed back before the effect after it runs. */
  async function accountsEffects(fx) {
    for (const f of fx) {
      if (!f) continue;
      if (f.type === 'call') {
        let answer;
        try {
          const r = await call({ method: f.method, path: f.path, ...(f.hasBody ? { body: f.body } : {}) });
          answer = { id: f.id, ok: true, status: r?.status ?? 200, payload: r?.payload ?? null };
        } catch (error) {
          answer = { id: f.id, ok: false, status: error?.status ?? 0, payload: error?.payload ?? null, ...(error?.network ? { network: true } : {}) };
        }
        await accountsEffects(accountsCommand('answer', answer));
      } else if (f.type === 'toast') toast(f.kind, f.title, f.body, f.ms);
      else if (f.type === 'changed') renderAccounts();
      else if (f.type === 'setData') applyAccountsData(f.data);
      else if (f.type === 'strength') view('accounts-strength', JSON.stringify(f.view));
      else if (f.type === 'copy') {
        let ok = false;
        try { ok = await copy(f.text); } catch {}
        await accountsEffects(accountsCommand('copied', { ok }));
      } else if (f.type === 'open') { try { open(f.url); } catch {} }
      else if (f.type === 'refresh') { await refresh(true); }
      else if (f.type === 'reload') { await refresh(true); await accountsEffects(accountsCommand('loadRegistry')); }
      else if (f.type === 'schedule') armAccountsTimer(f.provider, f.ms);
      else if (f.type === 'cancel') disarmAccountsTimer(f.provider);
      else if (f.type === 'networkChanged') {
        try { await accountsNetworkChanged(f.network); } catch {}
        await accountsEffects(accountsCommand('networked'));
      } else if (f.type === 'storageRemove') { try { storage?.removeItem(f.key); } catch {} }
      else if (f.type === 'setZone') { try { setDisplayTimeZone(f.zone); } catch {} }
      else if (f.type === 'later') { schedule(() => void accountsRun('later', { kind: f.kind }), f.ms); }
    }
  }
  /** A failed sign-out's words: the runtime's own port (`session/words.rs` `sign_out_failure`). */
  function signOutFailureText(error) {
    const code = typeof error?.payload?.code === 'string' ? error.payload.code : '';
    const status = Number.isFinite(error?.status) ? error.status : 0;
    try {
      const json = globalThis.aacWasm?.exports?.signOutFailure?.(error?.network === true, status, code);
      if (json) return JSON.parse(json);
    } catch {}
    return { title: 'Not signed out', body: 'Sign-out failed on the dashboard. Try again.' };
  }

  /** Copy through the clipboard, or the old selection trick when it is not allowed (account-actions.mjs `copyText`). */
  async function copyText(value, doc = globalThis.document, nav = globalThis.navigator) {
    try { if (nav?.clipboard?.writeText) { await nav.clipboard.writeText(value); return true; } } catch {}
    try {
      const area = doc.createElement('textarea');
      area.value = value; area.setAttribute('readonly', ''); area.style.position = 'fixed'; area.style.opacity = '0';
      doc.body.appendChild(area); area.select();
      const ok = doc.execCommand('copy');
      area.remove();
      return ok === true;
    } catch { return false; }
  }

  /** One command, queued behind the one before it: the controller's state has one owner, so two never interleave. */
  function accountsRun(name, arg = {}) {
    // one command at a time; a failure never leaves the queue broken or the caller with a rejection
    const run = accountsQueue.then(() => accountsEffects(accountsCommand(name, arg))).catch((error) => {
      try { console.error('Accounts & Settings could not finish', name, error); } catch {}
    });
    accountsQueue = run;
    return run;
  }
  // The controller is the runtime's (`leptos/src/accounts/controller/`): it owns the page state, and every effect it
  // returns is run here. The page and its runtime ship together, so there is no second owner to fall back to.
  /** The page's Sign-in block busy word ("logout"). */
  function setSigninBusy(busy) {
    void accountsRun('signinBusy', { busy }).then(renderAccounts);
  }
  const accounts = {
    /** The page state, as the view's context reads it. */
    get state() { return accountsStateObject(); },
    /** True when the controller ran the action (the frame's own commands fall through). */
    handle(action, value) {
      if (!accountsHandles(action)) return Promise.resolve(false);
      return accountsRun('handle', { action, value }).then(() => true, () => true);
    },
    loadRegistry: () => accountsRun('loadRegistry'),
    loadSignin: () => accountsRun('loadSignin'),
    loadPrefs: () => accountsRun('loadPrefs'),
    loadAll: () => accountsRun('loadAll'),
    /** The one-time move of an older build's local "Show on dashboard" list: the frame reads its storage. */
    migrateLocalHidden() {
      let arg = {};
      try { if (storage) arg = { storage: storage.getItem('aac-hidden-providers') }; } catch {}
      return accountsRun('migrate', arg);
    },
    reset() {
      for (const provider of [...accountsTimers.keys()]) disarmAccountsTimer(provider);
      void accountsRun('reset');
    },
  };
  /** Turn off (or on) the trusted local network: the saved check follows at once, then is read again. */
  async function accountsNetworkChanged(net) {
    if (authCheck && net && typeof net.trustLocalNetwork === 'boolean') {
      authCheck = { ...authCheck, trustedLocalNetwork: net.trustLocalNetwork, ...(net.connection && typeof net.connection === 'object' ? { connection: net.connection } : {}) };
    }
    await refreshAuthCheck();
  }

  // Claude "Open" progress (claude-open.mjs), as bridge.js runs it.
  const claudeOpen = createClaudeOpen({
    post: async (id, target) => {
      const { status, payload } = await send(`/api/claude/desktop-profiles/${encodeURIComponent(id)}/open`, {
        method: 'POST', body: JSON.stringify({ platform: target }), headers: { Prefer: 'respond-async' },
      });
      return { status, body: payload };
    },
    list: async () => {
      const payload = await request('/api/claude/desktop-profiles');
      if (Array.isArray(payload?.profiles)) profiles = payload.profiles;
      return payload;
    },
    schedule,
    cancel: cancelLater,
    clock: now,
    changed: () => { if (authenticated) render(); },
    finished: (id, v) => {
      if (!authenticated) return;
      const where = v.platform === 'windows' ? 'Windows' : 'Mac';
      if (v.state === 'opened') toast('ok', `Claude opened on ${where}`, 'It opened in its own desktop profile.');
      else if (v.state === 'failed' || v.state === 'blocked_uncertain') failure(v.text, `Claude did not open on ${where}`);
      else toast('info', `Opening Claude on ${where}`, v.text, 7000);
    },
  });

  // ---------------------------------------------------------------- rendering (bridge.js)
  function context(extra = {}) {
    return { profiles, platform, antigravityInventory, refreshing: !!refreshing && extra.refreshing !== false, intervalSeconds: refreshIntervalSeconds, username, host, openProgress: openProgress(claudeOpen.views(), profiles), ...extra };
  }
  /**
   * What only this page knows for the served views (aac-api `HomeContext`): its clock, interval, user and host, and
   * the browser's own format probe and zone offsets from time-format.mjs, which the runtime reads for each call. Empty
   * when the runtime cannot prove them: the caller reads no served view rather than send a context it cannot prove.
   */
  function homeContext() {
    try {
      const json = globalThis.aacWasm?.exports?.homeContext?.(JSON.stringify({ now: now(), platform, intervalSeconds: refreshIntervalSeconds, username, host }), pageFacts);
      return json ? JSON.parse(json) : null;
    } catch { return null; }
  }
  function rememberHomeOffer(offered) {
    homeOffered = offered;
    try { if (offered) storage?.setItem(HOME_VIEW_KEY, '1'); else storage?.removeItem(HOME_VIEW_KEY); } catch {}
  }
  function render() {
    if (!data || stopped) return;
    for (const item of needToasts(data, seenSignInNeeds)) toast(item.kind, item.title, item.body, 20000);
    pushHome();
    if (openDetailsId) renderDetails(openDetailsId);
    renderAccounts();
  }
  /**
   * Home's one source is the served view (GET /api/views/home): this page composes nothing. An answer draws its
   * view once; an answer with no view is the server's refusal line when it named one, and the preparing state when
   * it had nothing to compose from. A reading this page already drew stays drawn (the last view the server proved)
   * until an answer replaces it or a refusal does; a failed read never erases it.
   */
  function pushHome() {
    if (serverHome) {
      // The view belongs to the answer it arrived with. (It was built for the context that read sent; the page no
      // longer re-proves that context, because it never composes a view to compare with it.)
      if (serverHome.data === data) drawnHome = serverHome.json;
      serverHome = null;
    }
    // The bundled page and server ship together: a server that offers no Home view cannot draw Home at all.
    const refusal = homeDecline || (offerSeen && !homeOffered ? NO_HOME_OFFER : '');
    if (refusal) {
      drawnHome = null;
      if (pushedRefusal !== refusal) { pushedRefusal = refusal; view('home-refusal', refusal); }
      return;
    }
    // The reason is cleared before the view is pushed: the page never holds both (home.rs `parse`).
    if (pushedRefusal !== '') { pushedRefusal = ''; view('home-refusal', ''); }
    pushModel('dashboard', drawnHome ?? '');
  }
  /** The session lifetime the server reported: kept for the sign-in page, which a proxy visitor is not told. */
  function learnSessionHours(hours) {
    if (!Number.isInteger(hours) || hours <= 0) return;
    sessionHours = hours;
    rememberSessionHours(storage, hours);
  }
  /** Accounts & Settings (version 4): built in Rust (`accountsView`) while the page is open. */
  function renderAccounts() {
    if (stopped || (!serverData && authCheck?.accessMode !== 'open') || currentPage !== 'accounts') return;
    const st = accounts.state;
    // Settings reads the session (GET /api/auth/session) and changes its lifetime: the sign-in page follows.
    learnSessionHours(st.signin?.session?.sessionTimeoutHours);
    try {
      // The page state the runtime needs, in the shape `accounts/view/mod.rs` reads: plain JSON, no Maps.
      const ctx = {
        now: now(),
        zone: getDisplayTimeZone(),
        profiles,
        platform,
        antigravityInventory,
        refreshSeconds: refreshIntervalSeconds,
        refreshKnown: refreshSettingsKnown,
        updateJob,
        username,
        host,
        origin,
        transport,
        sessionHours,
        signedInAt: signedInAt(storage),
        serverVersion: serverData?.server?.version,
        registry: st.registry,
        flows: st.flows,
        lines: st.lines,
        busyAct: st.busyAct,
        visPending: st.visPending,
        check: authCheck,
        signin: st.signin,
        prefs: st.prefs,
        openProgress: Object.fromEntries([...openProgress(claudeOpen.views(), profiles)].map(([id, value]) => [id, value])),
        install: installRow(),
      };
      const data = serverData || { accounts: [], providers: [] };
      const exports = globalThis.aacWasm?.exports;
      // The view is the runtime's (`accountsView`, accounts/view/mod.rs): a page whose runtime lacks it draws nothing
      // rather than a second engine's copy.
      if (typeof exports?.accountsView !== 'function') return;
      let vm = null;
      try {
        const built = JSON.parse(exports.accountsView(JSON.stringify(data), JSON.stringify(ctx)));
        // A view this page does not know is not drawn at all: never half-draw it.
        if (built?.version === 4) vm = built;
      }
      catch (error) { try { console.error('Accounts & Settings could not be built in the runtime.', error); } catch {} }
      if (!vm) return;
      // the Settings "Home screen app" row state (device.mjs installRow), carried in the context above
      vm.install = ctx.install;
      // which builder drew this view, for the kit's row only (window.__aacLastAccounts carries the delivered view):
      // the `?e2e` decision is the frame's (dash.rs `e2ePage`), so a golden or a person never sees this key.
      if (globalThis.aacWasm?.exports?.e2ePage?.() === true) vm.builtBy = 'runtime';
      pushModel('accounts', JSON.stringify(vm));
    } catch (error) { try { console.error('Accounts & Settings could not be drawn.', error); } catch {} }
  }
  /**
   * The header's line is the runtime's (`dash.rs` `chromeView`, `aac-views::home::chrome_view`): the served Home view's
   * own `chrome` words, plus "Refreshing". It reads no formatter facts, so it is drawn for every page context.
   */
  function chromeLine(isRefreshing) {
    try {
      const json = globalThis.aacWasm?.exports?.chromeView?.(
        JSON.stringify(data ?? null), JSON.stringify({ now: now(), username, host }), isRefreshing === true);
      return json ? JSON.parse(json) : null;
    } catch { return null; }
  }
  function renderChrome(isRefreshing = false) {
    if (stopped || !(data || isRefreshing)) return;
    const chrome = chromeLine(isRefreshing);
    if (!chrome) return;
    // the connection dropped; the readings stay on screen and the status line says so
    if (!onlineState && !isRefreshing && chrome.statusLead === 'Updated') chrome.statusLead = 'Offline';
    pushModel('chrome', JSON.stringify({ statusLead: chrome.statusLead, statusStrong: chrome.statusStrong, statusMore: chrome.statusMore }));
  }
  // The Details panel's served copy: the server builds it from the dashboard answer this page drew (the same data, in
  // the same context). A newer generation, a Claude Open in progress (its line lives only here) or any refusal leaves
  // the page's own words in place.
  let detailsAsked = 0;
  async function servedDetails(id, sent, generation) {
    try {
      const home = homeContext();
      if (!home) return;
      const reply = await request(`/api/views/details?platform=${platform}&id=${encodeURIComponent(id)}&at=${encodeURIComponent(sent.updatedAt)}`, { headers: { 'X-AAC-Home-Context': encodeURIComponent(JSON.stringify(home)) } });
      if (generation !== detailsAsked || openDetailsId !== id || data !== sent) return;
      if (!reply || typeof reply !== 'object' || reply.id !== id) return;
      view('details', JSON.stringify(reply));
    } catch {
      // the page's own view stays: the server declined for this data (a newer generation, an Open running)
    }
  }
  function renderDetails(id) {
    const v = data ? detailsViewModel(data, id, context({ refreshing: false })) : null;
    if (!v) { openDetailsId = ''; view('details', ''); return; }
    openDetailsId = id;
    const generation = ++detailsAsked;
    const sent = data;
    view('details', JSON.stringify(v));
    // Ask for the server's view only where the dashboard offers Home (the cut build): the switched-off build, and the
    // kit's synthetic data, keep the page's own.
    if (!homeOffered || !sent || typeof sent.updatedAt !== 'string' || openProgress(claudeOpen.views(), profiles).size > 0) return;
    void servedDetails(id, sent, generation);
  }
  // ---------------------------------------------------------------- reading (bridge.js refresh)
  /** `gate`: the first read waits for the settings and the time zone, which bridge.js applied before it. */
  async function refresh(force = false, restart = false, gate = null) {
    if (!authenticated) return;
    if (refreshing && !force && !restart) return refreshing;
    const generation = ++refreshGeneration;
    const seenBefore = offerSeen;
    renderChrome(true);
    const operation = (async () => {
      try {
        let reply = null;
        let sent = null;
        if (homeOffered) {
          // The first read waits for the saved time zone and interval: the server builds the view in them.
          if (gate) await gate;
          sent = homeContext();
          // The page and its runtime ship together: a runtime that cannot build the context proves nothing.
          if (!sent) throw new Error('This page could not prove its own time formats.');
          try {
            reply = await request(`/api/views/home?platform=${platform}&refresh=${force}`, { headers: { 'X-AAC-Home-Context': encodeURIComponent(JSON.stringify(sent)) } });
          } catch (error) {
            // A sign-out, a dropped session or no connection is the refresh's answer. Anything else (the server stopped
            // offering it after a restart with the switch off, or it could not answer this time): read the three
            // answers as before, and ask for the server's view again once a dashboard answer offers it.
            if (gone() || error?.network || error?.status === 401) throw error;
            rememberHomeOffer(false);
          }
        }
        if (reply && (reply.schemaVersion !== 1 || !reply.dashboard)) throw new Error('Unsupported account dashboard response.');
        const [next, inventory, antigravityProfiles] = reply
          ? [reply.dashboard, Array.isArray(reply.profiles) ? { profiles: reply.profiles } : { profiles }, reply.antigravity ?? null]
          : await Promise.all([
            request(`/api/accounts/dashboard?platform=${platform}&refresh=${force}`),
            request('/api/claude/desktop-profiles').catch(() => ({ profiles })),
            request('/api/antigravity/profiles').catch(() => null),
            gate,
          ]);
        if (generation !== refreshGeneration || !authenticated) return;
        if (next?.schemaVersion !== 1 || !Array.isArray(next.accounts)) throw new Error('Unsupported account dashboard response.');
        const offeredNow = Array.isArray(next.server?.views) && next.server.views.includes('home');
        offerSeen = true;
        rememberHomeOffer(offeredNow);
        // A reply governs Home: its view is drawn, and its absence of one (with the server's reason, if it named
        // one) takes the last drawn view away. A read without a reply never erases a view the server proved.
        homeDecline = reply && typeof reply.decline === 'string' ? reply.decline : '';
        serverHome = reply?.view && typeof reply.view === 'object' && !Array.isArray(reply.view) ? { data: next, json: JSON.stringify(reply.view) } : null;
        if (reply && !serverHome) drawnHome = null;
        serverData = next;
        data = next;
        pushAccountsDashboard(next);
        // The server accepted the session just now: a later sign-out within the lifetime ended early.
        rememberSeen(storage, now());
        if (Number.isInteger(next.settings?.refreshIntervalSeconds)) applyRefreshInterval(next.settings.refreshIntervalSeconds);
        profiles = Array.isArray(inventory?.profiles) ? inventory.profiles : profiles;
        // An unavailable Antigravity read (null) is not "no saved profiles": it keeps the last state, and the
        // next answer that carries the inventory replaces it.
        if (antigravityProfiles !== null && antigravityProfiles !== undefined) antigravityInventory = antigravityProfiles;
        render();
        // The page's actions and refusals follow the accounts: read them again with each refresh while it is open
        if (currentPage === 'accounts') void accounts.loadRegistry();
        // A browser that had never read an answer asked its three answers (no offer was known to ask the view
        // route): now that the offer is known, read the served view for this data at once, or Home would keep
        // preparing until the next timer. Once per session, never on a failed view read.
        if (!seenBefore && !reply && homeOffered) void refresh(false, true);
      } catch (error) {
        if (generation === refreshGeneration && authenticated) failure(`${error.message} The last received readings stay visible.`, 'Refresh failed');
      }
    })();
    refreshing = operation;
    await operation;
    if (refreshing === operation) { refreshing = null; renderChrome(false); }
  }

  // ---------------------------------------------------------------- settings, updates, session (bridge.js)
  function applyRefreshInterval(seconds, confirmed = true) {
    if (!Number.isInteger(seconds) || seconds < 30 || seconds > 3600) return;
    refreshIntervalSeconds = seconds;
    refreshSettingsKnown = confirmed;
    pushRefreshInterval(seconds, confirmed);
    renderAccounts();
    if (usageTimer) cancelEvery(usageTimer);
    usageTimer = gone() ? 0 : every(() => { if (authenticated && !busy) void refresh(); }, seconds * 1000);
  }
  function pushRefreshInterval(seconds, confirmed) { view('refresh-interval', JSON.stringify({ seconds, confirmed })); }
  async function loadSettings() {
    if (authCheck?.accessMode === 'open') return;
    // The two independent reads fly together; each still applies (or fails) on its own, in order.
    const [settings, prefs] = await Promise.all([
      request('/api/accounts/settings').catch(() => null),
      request('/api/accounts/preferences').catch(() => null),
    ]);
    // the display time zone is shared with Analytics: a page that has gone sets nothing
    if (gone()) return;
    try { applyRefreshInterval(settings?.refreshIntervalSeconds); } catch {}
    try { if (prefs && typeof prefs.timeZone === 'string') setDisplayTimeZone(prefs.timeZone); } catch {}
  }
  function renderUpdate(done = false) {
    // The job and whether this press saw it finish; the wasm page words the Update apps button from them
    // (`accounts/update.rs`, `update_words`), so the words are not built twice.
    view('update', JSON.stringify({ job: updateJob, done }));
    renderAccounts();
  }
  async function updateStatus() {
    if (!authenticated || updateStatusPending) return;
    updateStatusPending = true;
    const observedJob = updateJob;
    const runningId = updateJob?.state === 'running' ? updateJob.id : null;
    try {
      const result = await request('/api/app-updates/status');
      if (!authenticated || updateJob !== observedJob) return;
      updateJob = result?.job || null;
      if (runningId && updateJob?.id === runningId && updateJob.state !== 'running' && updateCompletionId !== updateJob.id) {
        updateCompletionId = updateJob.id;
        // On finish the button morphs to a check for 2 s and the result appears in a toast.
        const results = Array.isArray(updateJob.results) ? updateJob.results : [];
        const count = (status) => results.filter((row) => row.status === status).length;
        const failed = count('failed') + count('restart_failed');
        const skippedN = count('skipped'), unknownN = count('unknown'), actionN = count('action_required'), heldN = count('held');
        const catalogN = results.filter(isCatalogPending).length;
        const incomplete = updateJob.state === 'failed' || failed > 0 || unknownN > 0;
        const title = incomplete ? 'App updates finished with issues' : count('updated') > 0 ? 'App updates finished' : 'App checks finished';
        toast(incomplete ? 'err' : 'ok', title, `${count('updated')} updated${catalogN ? `, ${catalogN} model${catalogN === 1 ? '' : 's'} not yet registered` : ''}, ${failed} failed, ${unknownN} unknown, ${heldN} held, ${count('current')} already current, ${count('not_installed')} not installed${actionN ? `, ${actionN} need action` : ''}${skippedN ? `, ${skippedN} skipped` : ''}. Details under Accounts & Settings.`, 7000);
        renderUpdate(true);
        cancelLater(updateDoneTimer);
        updateDoneTimer = schedule(() => renderUpdate(false), 2000);
        return;
      }
      renderUpdate(false);
    } catch { renderUpdate(false); } finally { updateStatusPending = false; }
  }
  /** GET /api/auth/setup: the session lifetime, which behind the LAN proxy is told only to a signed-in browser. */
  async function loadAuthSetup() {
    try {
      const setup = await request('/api/auth/setup');
      if (Number.isInteger(setup?.sessionTimeoutHours) && setup.sessionTimeoutHours > 0) { learnSessionHours(setup.sessionTimeoutHours); renderAccounts(); }
    } catch {}
  }
  /** GET /api/auth/check again; the copy in hand stays when it cannot be read. */
  async function refreshAuthCheck() {
    try { const status = await request('/api/auth/check'); if (status && typeof status === 'object') authCheck = status; } catch {}
  }
  /** Drop everything this session read (bridge.js signOut and sessionEnded); its work ends with it. */
  function forgetSession() {
    ended = true;
    lifetime?.abort();
    authenticated = false;
    refreshGeneration++; openDetailsId = ''; pushed.clear();
    data = null; serverData = null; pushAccountsDashboard(null); profiles = []; antigravityInventory = null;
    serverHome = null; drawnHome = null; homeDecline = ''; offerSeen = false; pushedRefusal = '';
    claudeOpen.reset();
    accounts.reset();
  }
  /** The server no longer knows this browser's session: say whether it ran out, ended early or was revoked. */
  function sessionEnded(reason = endedReason(lastSeenAt(storage), sessionHours, now()) || 'ended') {
    if (!authenticated) return;
    forgetSignIn(storage);
    forgetSession();
    emit('signed-out', JSON.stringify({ state: 'expired', reason }));
  }
  /**
   * Sign out. It is never held by a running save or Claude Open (`busy`). A failure is said in the page's own words,
   * and this browser then stays signed in.
   */
  async function signOut() {
    if (!authenticated) return { ok: false };
    if (loggingOut) return { ok: false };
    loggingOut = true;
    setSigninBusy('logout');
    try { await mutation('/api/auth/logout', {}); }
    catch (error) {
      loggingOut = false;
      setSigninBusy('');
      // a session another browser already signed out is signed out here too
      if (error?.payload?.code !== 'session_revoked') {
        if (authenticated) { const t = signOutFailureText(error); failure(t.body, t.title); }
        return { ok: false };
      }
    }
    loggingOut = false;
    if (!authenticated) return { ok: true };
    forgetSignIn(storage);
    forgetSession();
    emit('signed-out', JSON.stringify({ state: 'default', reason: '' }));
    return { ok: true };
  }

  // ---------------------------------------------------------------- actions (bridge.js ccsDashboardAction)
  async function run(action, value) {
    try {
      if (action === 'install-app') { await promptInstall(); renderAccounts(); return; }
      // One entry per Details session: a second row tapped while it is open swaps in place without stacking entries.
      if (action === 'details') { if (!openDetailsId) overlay.push(); renderDetails(value); return; }
      if (action === 'details-closed') { openDetailsId = ''; view('details', ''); overlay.consume(); return; }
      if (!authenticated) return;
      if (await accounts.handle(action, value)) return;
      if (busy) return;
      if (action === 'refresh') { await refresh(true); return; }
      if (action === 'launch') {
        const [id, target] = value.split(':');
        // the profile ids come from the server's inventory (GET /api/claude/desktop-profiles), never a fixed list
        const profile = profiles.find((row) => row?.id === id);
        if (!profile || !PROFILE_ID.test(id) || !['mac', 'windows'].includes(target)) throw new Error('Unknown Claude profile.');
        const launcher = profile[target];
        if (target === 'windows' && launcher?.canOpen !== true) {
          if (platform === 'windows' && launcher?.launchUri === `ccs-claude://launch/${id}`) { open(launcher.launchUri, true); return; }
          throw new Error('Remote Windows launcher is unavailable.');
        }
        // An Open of this profile that is already running (here, in a tray or another browser) is followed, never sent again.
        if (claudeOpen.running(id) || openProgress(null, profiles).has(id)) { toast('info', 'Claude is already opening', 'Its progress shows on the row.'); return; }
        let outcome;
        setBusy(true);
        try { outcome = await claudeOpen.start(id, target); }
        finally { setBusy(false); }
        if (outcome === 'opened' && authenticated) toast('info', `Opening Claude on ${target === 'mac' ? 'Mac' : 'Windows'}`, 'It opens in its own desktop profile.');
        return;
      }
      if (action === 'refresh-interval') {
        const seconds = parseIntervalLabel(value) ?? Number(String(value).replace(/s$/, ''));
        if (!Number.isInteger(seconds) || seconds < 30 || seconds > 3600) return;
        setBusy(true);
        try { const result = await mutation('/api/accounts/settings', { refreshIntervalSeconds: seconds }, 'PUT'); applyRefreshInterval(result.refreshIntervalSeconds); toast('ok', 'Refresh interval saved', `Usage refreshes every ${intervalLabel(result.refreshIntervalSeconds)}.`); }
        finally { setBusy(false); }
        return;
      }
      if (action === 'update-apps') {
        try {
          const result = await mutation('/api/app-updates/start', {}); updateJob = result.job;
        } catch (error) {
          const job = error?.payload?.job;
          if (error?.status !== 409 || !job || typeof job.id !== 'string' || !UPDATE_JOB_ID.test(job.id) || job.state !== 'running' || !Number.isFinite(Date.parse(job.startedAt)) || !Array.isArray(job.results) || job.results.length > 40) throw error;
          updateJob = job;
        }
        renderUpdate(false); return;
      }
      if (action === 'update-retry') {
        if (retryPending) return;
        retryPending = true;
        setBusy(true);
        try {
          const result = await mutation('/api/app-updates/retry', {}); updateJob = result.job;
        } catch (error) {
          const job = error?.payload?.job;
          const state = job?.state;
          if (error?.status !== 409 || !job || typeof job.id !== 'string' || !UPDATE_JOB_ID.test(job.id)
            || typeof state !== 'string' || state.length > 16 || !['running', 'completed', 'failed'].includes(state)
            || !Number.isFinite(Date.parse(job.startedAt)) || !Array.isArray(job.results) || job.results.length > 84) throw error;
          updateJob = job;
        } finally { retryPending = false; setBusy(false); }
        renderUpdate(false); return;
      }
      if (action === 'update-cancel') {
        const result = await mutation('/api/app-updates/cancel', {}); updateJob = result.job;
        renderUpdate(false); return;
      }
    } catch (error) {
      if (action === 'refresh-interval') pushRefreshInterval(refreshIntervalSeconds, refreshSettingsKnown);
      if (authenticated) failure(error?.message || 'Unable to complete the action.');
    }
  }

  /** The frame's Back over an open overlay: it closes the top-most one (bridge.js popstate). */
  function back() {
    if (openDetailsId) { openDetailsId = ''; view('details', ''); return true; }
    return false;
  }

  return {
    /**
     * The frame is signed in: read everything bridge.js read when it started in the frame's iframe (checkSession,
     * loadSettings, refresh, updateStatus, afterSignIn), the independent reads together, then arm its timers.
     * `check` is the frame session's GET /api/auth/check (it read it to sign in), `username` its user.
     */
    async start({ check = null, username: name = '' } = {}) {
      if (started || stopped) return;
      started = true;
      authenticated = true;
      username = typeof name === 'string' ? name : '';
      authCheck = check && typeof check === 'object' ? check : null;
      // what the frame's session learned while signing in (leptos/src/session keeps it in the same storage)
      sessionHours = rememberedSessionHours(storage) || sessionHours;
      if (!authCheck) await refreshAuthCheck();
      else void refreshAuthCheck().then(() => renderAccounts());
      if (gone()) return;
      // Behind the LAN proxy the session length is only told to a signed-in browser (bridge.js checkSession).
      if (authCheck?.authenticated === true) void loadAuthSetup();
      const open = authCheck?.accessMode === 'open';
      const settings = loadSettings();
      await Promise.all([refresh(false, false, settings), ...(open ? [] : [updateStatus()])]);
      if (gone()) return;
      if (!open) { try { await accounts.migrateLocalHidden(); } catch {} }
      if (currentPage === 'accounts' && !open) await accounts.loadAll();
      if (gone()) return;
      applyRefreshInterval(refreshIntervalSeconds, refreshSettingsKnown);
      intervals.push(every(() => { if (authenticated && updateJob?.state === 'running') void updateStatus(); }, 3_000));
      intervals.push(every(() => { if (authenticated && updateJob?.state !== 'running') void updateStatus(); }, 30_000));
      // "Updated 1m ago" and the reset countdowns stay current between refreshes.
      intervals.push(every(() => { if (authenticated && !refreshing) renderChrome(false); }, 15_000));
      intervals.push(every(() => { if (authenticated && !refreshing && !busy) render(); }, 60_000));
    },
    /** The tab on screen (frame.rs `show`): Accounts & Settings reads its own blocks when it comes on screen. */
    page(id) {
      if (gone() || typeof id !== 'string') return;
      const page = id === 'accounts' ? 'accounts' : id === 'home' ? 'home' : 'other';
      if (page === currentPage) return;
      currentPage = page;
      if (page === 'accounts' && authenticated) { renderAccounts(); if (authCheck?.accessMode !== 'open') { void accounts.loadAll(); void updateStatus(); } }
    },
    /** One of the page's action kinds (page_actions.rs); false, and nothing run, for any other. */
    act(kind, value) {
      if (gone() || typeof kind !== 'string' || !dashboardActionKinds().has(kind)) return false;
      void run(kind, typeof value === 'string' ? value : '');
      return true;
    },
    /**
     * The frame's own commands: Refresh and Update apps (frame.rs). `done`, when given, is called once the command has
     * finished (a refresh: its reads answered or failed, or it was not run at all), so the header's Refresh can stop
     * spinning when the work does.
     */
    command(action, done) {
      if (gone() || !frameCommandKinds().has(action)) return false;
      const ran = run(action, '');
      if (typeof done === 'function') ran.then(() => finished(done), () => finished(done));
      return true;
    },
    signOut,
    back,
    /** The window came back on screen or online: Update apps reads its state (bridge.js focus listener). */
    focused() { if (authenticated) void updateStatus(); },
    /** The server's accounts-changed hint (/ws): accounts were written (a key saved in another browser, a visibility
     * save, a collection landed); re-read so Home draws them without a reload. A burst coalesces into one read; a read
     * in flight is superseded — its answer predates the write. */
    accountsChanged() {
      if (gone() || !authenticated || accountsHintTimer) return;
      accountsHintTimer = schedule(() => {
        accountsHintTimer = 0;
        void refresh(false, true);
      }, 250);
    },
    online(value) { setOnline(value); },
    /** The install prompt was captured or used up, or the display mode changed: the "Home screen app" row follows. */
    installChanged() { if (!stopped) renderAccounts(); },
    /** The frame signed out (the page is gone): nothing more is read or sent. */
    stop() {
      if (stopped) return;
      stopped = true;
      lifetime?.abort();
      authenticated = false;
      refreshGeneration++;
      claudeOpen.reset();
      accounts.reset();
      for (const id of intervals.splice(0)) cancelEvery(id);
      if (usageTimer) cancelEvery(usageTimer);
      usageTimer = 0;
      cancelLater(updateDoneTimer);
      cancelLater(accountsHintTimer);
      accountsHintTimer = 0;
    },
    /** For tests and the kit. */
    state() {
      return { started, stopped, authenticated, busy, currentPage, openDetailsId, refreshIntervalSeconds, hasData: !!data };
    },
  };
}

/** Calls a caller's completion callback; its own failure is never the command's. */
function finished(done) {
  try { done(); } catch {}
}

let installs = 0;

/**
 * Starts the frame's dashboard: `window.aacFrameDashboard` holds the calls (a previous one is stopped) and its `id`
 * (numbered from 1, so a page drives and stops only the controller it installed, dash.rs), and every view
 * is sent as an `aac-dash` event whose detail is `{key, json}`. Details takes one Back entry below 1280 px, as
 * bridge.js gave it; a Back press over it closes it. The kit's `?e2e` hooks (`window.__aacLastAccounts`,
 * `window.__aacToasts`) are the frame's now (leptos/src/dash.rs), set from the views and notes it receives.
 */
export function installFrameDashboard(win = globalThis) {
  win.aacFrameDashboard?.stop?.();
  const agent = String(win.navigator?.userAgent || '');
  const storage = (() => { try { return win.localStorage; } catch { return null; } })();
  const send = (key, json) => {
    try { win.dispatchEvent(new win.CustomEvent('aac-dash', { detail: { key, json } })); } catch {}
  };
  // ---- Back entries (leptos/src/overlay_history.rs, row 39): below 1280 px a Details session takes one history
  // entry, Back closes it, and closing it takes the entry back — never a tab's. The frame installs
  // `window.aacFrameOverlay`; its popstate handler closes Details itself, so this controller only answers `back()`.
  // ---- the Settings "Home screen app" row (bridge.js currentInstallRow and promptInstall). Chromium's install prompt is
  // captured by the page itself before any module loads (leptos/index.html keeps it as `__aacInstallPrompt`).
  const installRow = () => {
    let standalone = false;
    let appleMobile = false;
    try { standalone = win.matchMedia?.('(display-mode: standalone)')?.matches === true || win.navigator?.standalone === true; } catch {}
    try { appleMobile = isAppleMobile(agent, { touchPoints: win.navigator?.maxTouchPoints ?? 0 }); } catch {}
    return installRowFor({ standalone, deferredPrompt: !!win.__aacInstallPrompt, appleMobile });
  };
  /** The `install-app` action: show the captured install prompt once, then drop it (bridge.js promptInstall). */
  const promptInstall = async () => {
    const prompt = win.__aacInstallPrompt;
    win.__aacInstallPrompt = null;
    if (!prompt || typeof prompt.prompt !== 'function') return;
    try { await prompt.prompt(); } catch {}
  };
  const controller = createFrameDashboard({
    fetch: (...args) => win.fetch(...args),
    storage,
    location: win.location,
    platform: /Windows/i.test(agent) ? 'windows' : 'mac',
    emit: send,
    copy: (value) => copyText(value, win.document, win.navigator),
    open: (url, here = false) => {
      if (here) { win.location.href = url; return; }
      try { win.open?.(url, '_blank', 'noopener'); } catch {}
    },
    installRow,
    promptInstall,
    overlay: win.aacFrameOverlay ?? { depth: () => 0, push() {}, consume() {} },
  });
  const onFocus = () => controller.focused();
  const onOnline = () => controller.online(true);
  const onOffline = () => controller.online(false);
  const onInstall = () => controller.installChanged();
  let standaloneQuery = null;
  try { standaloneQuery = win.matchMedia?.('(display-mode: standalone)') ?? null; } catch {}
  win.addEventListener?.('focus', onFocus);
  win.addEventListener?.('online', onOnline);
  win.addEventListener?.('offline', onOffline);
  // the page captured or lost the install prompt (leptos/index.html), or the app was installed while open
  win.addEventListener?.('aac-install', onInstall);
  try { standaloneQuery?.addEventListener?.('change', onInstall); } catch {}
  // ---- accounts-changed hints (/ws): the frame owns one socket for every hint kind (leptos/src/hints.rs); its
  // accounts-changed subscription calls this controller's `accountsChanged`, so Home draws a write made in another
  // browser without a reload. The controller no longer opens a socket of its own.
  // It starts from the frame session's check and user (leptos/src/session): they were read to sign in.
  const start = controller.start;
  controller.start = (options = {}) => {
    let check = null;
    let username = '';
    try {
      check = win.aacFrameSession?.authCheck?.() ?? null;
      username = win.aacFrameSession?.view?.()?.username ?? '';
    } catch {}
    return start({ check, username, ...options });
  };
  const stop = controller.stop;
  controller.stop = () => {
    win.removeEventListener?.('focus', onFocus);
    win.removeEventListener?.('online', onOnline);
    win.removeEventListener?.('offline', onOffline);
    win.removeEventListener?.('aac-install', onInstall);
    try { standaloneQuery?.removeEventListener?.('change', onInstall); } catch {}
    stop();
  };
  controller.id = ++installs;
  win.aacFrameDashboard = controller;
  return controller;
}
