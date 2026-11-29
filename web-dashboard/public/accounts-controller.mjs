import { COMPUTERS } from './computers.mjs';
// The Accounts & Settings controller: the state behind every sign-in and sign-out control (the inline flows,
// the lines under rows, the trash, show and hide, the password change, other browsers, paired trays and the
// trusted local network) and what each action sends. All I/O is injected, so tests/accounts-controller.test.mjs
// drives every action and every error code with a fake server; frame-dashboard.mjs wires it to fetch, toasts and the
// Accounts & Settings page.
//
// deps:
//   call(request) -> { status, payload }       one request (account-actions.mjs `requests`); a refusal throws an
//                                               Error with { status, payload, headers }
//   changed()                                  the state changed: draw Accounts & Settings again
//   toast(kind, title, body, ms)               a result or a failure
//   refresh()                                  re-read the dashboard (after any saved change)
//   data() -> the dashboard response            (settings, accounts, providers) as last received
//   setData(next)                               replace the dashboard response (visibility saved)
//   strength(view)                              the change-password strength hint (one keystroke)
//   copy(text) -> Promise<boolean>, open(url)   the code and the verification page
//   schedule(fn, ms) / cancel(id), now()        timers and the clock (fake in tests)
//   storage                                     localStorage, for the one-time migration of "Show on dashboard"
//   networkChanged(view) -> Promise              local network trust was saved: the bridge's copy of
//                                               GET /api/auth/check follows it (the sign-in page's note)
import { requests, errorText, jobFinished, profileNameProblem, claudeIdProblem, claudeEmailProblem, keyProblem, webSessionProblem, suggestName, passwordProblem, passwordChangedToast, revokeAllToast, terminalCommand, PROVIDER_LABELS, labelProblem, emailProblem } from './account-actions.mjs';
import { setDisplayTimeZone } from './time-format.mjs';
import { strength as passwordStrength } from './auth-view.mjs';
import { statusWord, platformLabel } from './view-model.mjs';
import { lazyFormat } from './time-format.mjs';
import { LOG_SOURCE_HOSTS, LOG_SOURCE_TOOL_LABEL, LOG_SOURCE_PATH_HINT, logSourceHostId } from './accounts-view.mjs';

export const JOB_POLL_MS = 2_000;
/** Terminal sign-in watch: poll the inventory this often, give up after this long (the CLI itself times out at 15 min). */
export const TERMINAL_POLL_MS = 5_000;
export const TERMINAL_WATCH_MS = 15 * 60_000;
export const LEGACY_HIDDEN_KEY = 'aac-hidden-providers';
const PROVIDERS = Object.keys(PROVIDER_LABELS);
const KEY_PROVIDERS = ['kimi-code', 'zai', 'opencode-go', 'mistral'];
const WEB_SESSION_SURFACES = Object.freeze({ qwen: 'qwen', 'opencode-go': 'opencode-wallet', muse: 'muse' });
const text = value => typeof value === 'string' ? value : '';
const label = provider => PROVIDER_LABELS[provider] || 'This provider';
const dayFmt = lazyFormat({ month: 'short', day: 'numeric' });
const REFUSALS = new Set(['account_active', 'account_default', 'account_protected', 'last_account', 'activation_running', 'signin_running', 'app_running', 'app_state_unknown']);
/**
 * The actions that send a change; the local ones (open or close a flow, copy the code, type, cancel a sign-in) are
 * not among them.
 */
export const MUTATING_ACTIONS = Object.freeze(new Set([
  'accounts-show', 'accounts-tray', 'account-show', 'account-tray', 'account-rename', 'signin-again', 'signin', 'session-signin', 'recheck', 'flow-submit', 'flow-retry',
  'flow-open-app', 'flow-recheck', 'web-session-pick', 'remove-wallet', 'claude-host', 'remove', 'remove-commit', 'restore', 'restore-commit', 'purge', 'others-out', 'network-off',
  'network-on', 'pw-submit', 'device-revoke', 'devices-revoke-all', 'session-lifetime', 'time-zone',
  'cleanup-auto', 'cleanup-now', 'logsource-add', 'logsource-remove',
]));

const LOG_SOURCE_FIELD_PATH = /^[A-Za-z][A-Za-z0-9_]*(?:\.[A-Za-z][A-Za-z0-9_]*)*$/;
const LOG_SOURCE_MAPPING_KEYS = ['timestamp', 'model', 'inputTokens', 'outputTokens', 'cost'];

/**
 * Why an extra usage-log location is not addable ('' when it is). Mirrors the server's
 * `isUsageLogSource` so the form refuses what PUT /api/accounts/preferences would refuse.
 */
export function logSourceProblem(tool, host, location, mapping) {
  const hosts = LOG_SOURCE_HOSTS[tool];
  if (!hosts) return 'Pick a tool for the extra location.';
  if (!hosts.includes(host)) {
    const labels = hosts.map(platformLabel);
    const names = labels.length < 2 ? labels.join('') : `${labels.slice(0, -1).join(', ')} and ${labels[labels.length - 1]}`;
    return `${LOG_SOURCE_TOOL_LABEL[tool]} usage is only scanned on ${names}.`;
  }
  const hint = LOG_SOURCE_PATH_HINT[tool];
  if (typeof location !== 'string' || !location || location.length > 1024 || location.includes('\0'))
    return `Enter the absolute path to ${hint}.`;
  const absolute = location.startsWith('/') || (COMPUTERS[host]?.os === 'windows' && /^[A-Za-z]:[\\/]/.test(location));
  if (!absolute || location.includes('..')) return `Enter the absolute path to ${hint}, with no "..".`;
  if (tool === 'jsonl') {
    if (!mapping || typeof mapping !== 'object' || Array.isArray(mapping))
      return 'A generic JSONL source needs its row field mapping: timestamp and model at least.';
    for (const key of Object.keys(mapping)) {
      if (!LOG_SOURCE_MAPPING_KEYS.includes(key)) return `The mapping has no "${key}" field.`;
      if (typeof mapping[key] !== 'string' || !LOG_SOURCE_FIELD_PATH.test(mapping[key]))
        return `The "${key}" mapping is not a dot path (like usage.input_tokens).`;
    }
    if (typeof mapping.timestamp !== 'string') return 'The mapping needs a timestamp field.';
    if (typeof mapping.model !== 'string') return 'The mapping needs a model field.';
  } else if (mapping !== undefined && mapping !== null) {
    return 'Only generic JSONL sources take a field mapping.';
  }
  return '';
}

/**
 * The inventory's verifiedAt for one terminal flow's profile (undefined when the
 * profile is not saved yet). Inventory ids are bare profile names; account ids
 * carry the `antigravity:profile:` prefix.
 */
export function terminalVerifiedAt(inventory, accountId) {
  const profiles = Array.isArray(inventory?.profiles) ? inventory.profiles : [];
  const name = String(accountId || '').split(':').pop();
  const found = profiles.find(p => p && (p.id === accountId || p.id === name));
  return typeof found?.verifiedAt === 'string' ? found.verifiedAt : undefined;
}

export function createAccountsController(deps) {
  const {
    call, changed = () => {}, toast = () => {}, refresh = async () => {}, data = () => null, setData = () => {},
    strength = () => {}, copy = async () => false, open = () => {}, schedule = setTimeout, cancel = clearTimeout,
    now = Date.now, storage = null, networkChanged = async () => {},
  } = deps;
  const state = {
    registry: null,
    flows: {},
    lines: {},
    busyAct: '',
    // "Show on dashboard" and "Show in tray" saves queued or in flight: 'show:<provider>' and 'tray:<provider>',
    // and one account's own switches: 'acct-show:<id>' and 'acct-tray:<id>'
    visPending: [],
    signin: { session: null, devices: null, devicesError: false, network: null, pw: blankPassword(), busy: '' },
    prefs: { data: null, busy: '', cleanupBusy: false, cleanupNote: '' },
  };
  const timers = {};
  // sign-in jobs this page closed (Cancel, Done, Close): a registry read never opens them again
  const dismissedJobs = new Set();
  const cancelledFlows = new Set();
  // Write-only pasted cookies held only in closure memory while picking a workspace/team (never in state.flows).
  const pendingWebSecrets = new Map();
  // visibility saves run one at a time, each from the lists the one before it saved
  let visibilityChain = Promise.resolve();
  let serial = 0;
  let migrated = false;

  function blankPassword() { return { open: false, busy: false, done: false, field: '', error: '', nonce: 0, strength: null }; }
  const fail = (error, ctx = {}, kind = 'err') => { const t = errorText(error, ctx); toast(kind, t.title, t.body, 6400); return t; };
  const accountOf = id => (data()?.accounts || []).find(account => account?.id === id)
    || (state.registry?.accounts || []).find(account => account?.id === id) || null;
  const accountsOf = provider => (data()?.accounts || []).filter(account => account?.provider === provider);
  const providerOf = id => accountOf(id)?.provider || (String(id).includes(':') ? String(id).split(':')[0] : String(id).startsWith('plan-opencode-go-console-') ? 'opencode-go' : '');
  const nameOf = id => { const a = accountOf(id); return text(a?.email) || text(a?.label) || 'this account'; };

  // ------------------------------------------------------------ loading
  async function loadRegistry() {
    try { state.registry = (await call(requests.registry())).payload || null; }
    catch (error) {
      // an older server has no registry: the page then draws only what the dashboard response says
      if (error?.status !== 404) state.registry = state.registry || null;
    }
    resumeJobs();
    changed();
  }
  /**
   * A sign-in still running on the server that this page shows no flow for (the page was reloaded, or the
   * sign-in was started in another browser) opens its flow again, so its code, its status and Cancel are
   * never lost while the job waits.
   */
  function resumeJobs() {
    for (const job of Array.isArray(state.registry?.jobs) ? state.registry.jobs : []) resumeJob(job);
  }
  /** Follows a running job in its provider's flow. `replace` lets it take over a flow that is open. */
  function resumeJob(job, replace = false) {
    const provider = text(job?.provider), id = text(job?.id);
    if (!PROVIDERS.includes(provider) || !id || jobFinished(job)) return false;
    const open = state.flows[provider];
    if (open?.job?.id === id) return true;
    if (!replace && (open || dismissedJobs.has(id))) return false;
    const again = job.mode === 'signin-again';
    const accountId = text(job.accountId) || null;
    startJob(provider, { serial: ++serial, provider, type: again ? 'job-again' : 'job-add', accountId, name: text(job.profileName), email: again ? nameOf(accountId) : '' }, job);
    return true;
  }
  /**
   * A 409 `job_running` names the sign-in that is already running for this provider or account: the page shows
   * that one (its code and Cancel) instead of a refusal that points at nothing.
   */
  async function adoptRunning(provider, error) {
    const jobId = text(error?.payload?.jobId);
    if (error?.payload?.code !== 'job_running' || !jobId) return false;
    try {
      const { payload } = await call(requests.job(jobId));
      if (payload?.provider !== provider || !resumeJob(payload, true)) return false;
    } catch { return false; }
    toast('info', 'A sign-in was already running', `It is shown under ${label(provider)}. Finish it or cancel it before starting another.`);
    return true;
  }
  async function loadSignin() {
    const s = state.signin;
    const [session, devices, network] = await Promise.allSettled([call(requests.session()), call(requests.devices()), call(requests.network())]);
    s.session = session.status === 'fulfilled' ? session.value.payload : null;
    if (devices.status === 'fulfilled' && Array.isArray(devices.value.payload?.devices)) { s.devices = devices.value.payload.devices; s.devicesError = false; }
    else { s.devices = null; s.devicesError = true; }
    s.network = network.status === 'fulfilled' ? network.value.payload : null;
    changed();
  }
  async function loadPrefs() {
    try {
      const { payload } = await call(requests.preferences());
      if (payload && typeof payload === 'object') {
        state.prefs.data = payload;
        if (typeof payload.timeZone === 'string') setDisplayTimeZone(payload.timeZone);
      }
    } catch { state.prefs.data = state.prefs.data || null; }
    changed();
  }
  async function loadAll() { await Promise.all([loadRegistry(), loadSignin(), loadPrefs()]); }
  /** After a saved change: the dashboard response, then the registry (its actions and refusals follow it). */
  async function reload() { await refresh(); await loadRegistry(); }

  // ------------------------------------------------------------ "Show on dashboard" and "Show in tray"
  function lists() {
    const settings = data()?.settings || {};
    return {
      hiddenProviders: Array.isArray(settings.hiddenProviders) ? settings.hiddenProviders : [],
      hiddenAccountIds: Array.isArray(settings.hiddenAccountIds) ? settings.hiddenAccountIds : [],
    };
  }
  function applyVisibility(saved) {
    const current = data();
    if (!current || !saved) return;
    const settings = { ...(current.settings || {}) };
    if (Array.isArray(saved.hiddenProviders)) settings.hiddenProviders = saved.hiddenProviders;
    if (Array.isArray(saved.hiddenAccountIds)) settings.hiddenAccountIds = saved.hiddenAccountIds;
    if (Array.isArray(saved.trayHiddenProviders)) settings.trayHiddenProviders = saved.trayHiddenProviders;
    if (Array.isArray(saved.trayHiddenAccountIds)) settings.trayHiddenAccountIds = saved.trayHiddenAccountIds;
    const hidden = new Set(settings.hiddenProviders || []);
    const tray = new Set(settings.trayHiddenProviders || []);
    const hiddenIds = new Set(settings.hiddenAccountIds || []);
    const trayIds = new Set(settings.trayHiddenAccountIds || []);
    const trayKnown = Array.isArray(settings.trayHiddenProviders) || Array.isArray(settings.trayHiddenAccountIds);
    setData({
      ...current, settings,
      providers: Array.isArray(current.providers) ? current.providers.map(p => ({ ...p, visible: !hidden.has(p.id), ...('trayVisible' in p || Array.isArray(settings.trayHiddenProviders) ? { trayVisible: !tray.has(p.id) } : {}) })) : current.providers,
      // `hidden` follows only the dashboard lists and `trayHidden` only the tray lists
      accounts: Array.isArray(current.accounts) ? current.accounts.map(a => ({ ...a, hidden: hidden.has(a.provider) || hiddenIds.has(a.id), ...('trayHidden' in a || trayKnown ? { trayHidden: tray.has(a.provider) || trayIds.has(a.id) } : {}) })) : current.accounts,
    });
  }
  /** Runs one visibility save after the ones before it; the chain itself never rejects. */
  function serialVisibility(task) {
    const run = visibilityChain.then(task);
    visibilityChain = run.catch(() => {});
    return run;
  }
  /**
   * One toggle's save. Its key stays in `visPending` (the toggles wait) until it is saved; another action ending
   * meanwhile does not release them. Each save reads the lists the save before it left, and sends only its own.
   */
  function queueVisibility(key, task) {
    state.visPending = [...state.visPending, key]; changed();
    return serialVisibility(task).catch(() => {}).finally(() => {
      const at = state.visPending.indexOf(key);
      if (at >= 0) state.visPending = [...state.visPending.slice(0, at), ...state.visPending.slice(at + 1)];
      changed();
    });
  }
  function setShown(provider, show) {
    if (!PROVIDERS.includes(provider)) return;
    return queueVisibility(`show:${provider}`, async () => {
      try {
        const { payload } = await call(requests.visibilityDelta('hiddenProviders', show ? [] : [provider], show ? [provider] : []));
        applyVisibility(payload);
        toast('info', show ? `${label(provider)} shown on the dashboard` : `${label(provider)} hidden from the dashboard`, 'Saved on the dashboard: every browser follows this choice.');
      } catch (error) { fail(error, { provider }); }
    });
  }
  function setTrayShown(provider, show) {
    if (!PROVIDERS.includes(provider) || !Array.isArray(data()?.settings?.trayHiddenProviders)) return;
    return queueVisibility(`tray:${provider}`, async () => {
      const current = data()?.settings?.trayHiddenProviders;
      if (!Array.isArray(current)) return;
      try {
        const { payload } = await call(requests.visibilityDelta('trayHiddenProviders', show ? [] : [provider], show ? [provider] : []));
        applyVisibility(payload);
        toast('info', show ? `${label(provider)} shown in the trays` : `${label(provider)} hidden from the trays`, 'Saved on the dashboard: the Mac and Windows trays follow on their next refresh.');
      } catch (error) { fail(error, { provider }); }
    });
  }
  /** An account id the server accepts in a visibility list (account-visibility.ts). */
  const ACCOUNT_ID = /^(?:[a-z0-9][a-z0-9-]{0,31}(?::[A-Za-z0-9@._+-]{1,128}){1,2}|plan-opencode-go-console-(?:mac|web)-[a-f0-9]{12})$/;
  /** One account's "Show on dashboard": only `hiddenAccountIds` is sent, so its tray switch is never touched. */
  function setAccountShown(id, show) {
    const settings = data()?.settings;
    if (!ACCOUNT_ID.test(id) || !Array.isArray(settings?.hiddenAccountIds)) return;
    return queueVisibility(`acct-show:${id}`, async () => {
      const current = data()?.settings?.hiddenAccountIds;
      if (!Array.isArray(current)) return;
      try {
        const { payload } = await call(requests.visibilityDelta('hiddenAccountIds', show ? [] : [id], show ? [id] : []));
        applyVisibility(payload);
        toast('info', show ? `${nameOf(id)} shown on the dashboard` : `${nameOf(id)} hidden from the dashboard`, 'Saved on the dashboard: every browser follows this choice. The trays keep their own switch.');
      } catch (error) { fail(error, { provider: providerOf(id) }); }
    });
  }
  /** One account's "Show in tray": only `trayHiddenAccountIds` is sent, so its dashboard switch is never touched. */
  /**
   * The row a save answers with names the account at once: the dashboard copy the pages draw is patched with the
   * saved name and the owner's email (which shows only where the provider reports none), so Accounts and Home draw
   * the new row before the next dashboard read arrives. The read that follows keeps the server's own row.
   */
  function nameSaved(id, label, ownerEmail) {
    const current = data();
    if (!current || !Array.isArray(current.accounts) || !label) return;
    let found = false;
    const accounts = current.accounts.map(account => {
      if (!account || account.id !== id) return account;
      found = true;
      const next = { ...account, label };
      if (text(account.email) || ownerEmail === undefined) return next;
      if (ownerEmail) next.ownerEmail = ownerEmail; else delete next.ownerEmail;
      return next;
    });
    if (found) setData({ ...current, accounts });
  }
  /**
   * One account's display name ("<id>\n<new label>"), and its display email when the row offers the field
   * ("<id>\n<new label>\n<email>", empty clears it); the id never changes.
   */
  async function renameAccount(value) {
    const [id = '', raw = '', ...rest] = value.split('\n');
    const withEmail = rest.length > 0;
    const next = String(raw).trim();
    const mail = withEmail ? String(rest.join('')).trim() : '';
    const problem = labelProblem(next) || (withEmail ? emailProblem(mail) : '');
    if (!id || problem) {
      if (id) state.lines[id] = { kind: 'rename', title: problem, body: '' };
      changed();
      return;
    }
    const before = accountOf(id);
    const renamed = next !== text(before?.label).trim();
    const mailChanged = withEmail && mail !== text(before?.ownerEmail);
    delete state.lines[id];
    changed();
    try {
      const { payload } = await call(requests.renameAccount(id, next, withEmail ? mail || null : undefined));
      delete state.lines[id];
      // The saved row answers with the stored display email where the server keeps one, so the page draws
      // what was saved rather than the draft (the name is the one this page sent and the server accepted).
      const saved = payload?.account || {};
      nameSaved(id, next, withEmail ? ('ownerEmail' in saved ? text(saved.ownerEmail) : mail) : undefined);
      if (!renamed && mailChanged) toast('ok', mail ? `Email saved for ${next}` : `Email removed from ${next}`, mail ? `${mail} shows under the name.` : 'Only the name shows now.');
      else toast('ok', `Renamed to ${next}`, mailChanged ? (mail ? `${mail} shows under the name.` : 'The email under it was removed.') : 'It shows under that name everywhere.');
      await reload();
    } catch (error) {
      if (error?.payload?.code === 'unknown_account') {
        delete state.lines[id];
        toast('info', 'Account not found', 'It may have been removed in another browser. The list is refreshed.');
        await reload();
        return;
      }
      const t = errorText(error, { provider: providerOf(id) });
      state.lines[id] = { kind: 'rename', title: t.title, body: t.body };
      changed();
    }
  }
  function setAccountTrayShown(id, show) {
    if (!ACCOUNT_ID.test(id) || !Array.isArray(data()?.settings?.trayHiddenAccountIds)) return;
    return queueVisibility(`acct-tray:${id}`, async () => {
      const current = data()?.settings?.trayHiddenAccountIds;
      if (!Array.isArray(current)) return;
      try {
        const { payload } = await call(requests.visibilityDelta('trayHiddenAccountIds', show ? [] : [id], show ? [id] : []));
        applyVisibility(payload);
        toast('info', show ? `${nameOf(id)} shown in the trays` : `${nameOf(id)} hidden from the trays`, 'Saved on the dashboard: the Mac and Windows trays follow on their next refresh. The dashboard keeps its own switch.');
      } catch (error) { fail(error, { provider: providerOf(id) }); }
    });
  }
  /**
   * Once: a "Show on dashboard" choice an older build saved in this browser moves to the server, then the
   * browser's copy is cleared. Nothing is sent when there is nothing to move or the server cannot store it.
   */
  async function migrateLocalHidden() {
    if (migrated || !storage) return false;
    let local = [];
    try { const parsed = JSON.parse(storage.getItem(LEGACY_HIDDEN_KEY) || '[]'); local = Array.isArray(parsed) ? parsed.filter(id => PROVIDERS.includes(id)) : []; }
    catch { local = []; }
    const settings = data()?.settings;
    if (!settings || settings.visibilityAvailable === false) return false;
    migrated = true;
    if (!local.length) { try { storage.removeItem(LEGACY_HIDDEN_KEY); } catch {} return false; }
    try {
      await serialVisibility(async () => {
        const { hiddenProviders } = lists();
        const union = [...new Set([...hiddenProviders, ...local])];
        if (union.length !== hiddenProviders.length) applyVisibility((await call(requests.visibilityDelta('hiddenProviders', local, []))).payload);
      });
      try { storage.removeItem(LEGACY_HIDDEN_KEY); } catch {}
      changed();
      return true;
    } catch { migrated = false; return false; }
  }

  // ------------------------------------------------------------ flows
  function setFlow(provider, flow) { if (flow) state.flows[provider] = { serial: ++serial, ...flow, provider }; else delete state.flows[provider]; changed(); }
  function stopPolling(provider) { if (timers[provider]) { cancel(timers[provider]); delete timers[provider]; } }
  function closeFlow(provider) {
    stopPolling(provider);
    pendingWebSecrets.delete(provider);
    const id = text(state.flows[provider]?.job?.id);
    if (id) dismissedJobs.add(id);
    delete state.flows[provider]; changed();
  }
  function takenProfiles(provider) {
    return accountsOf(provider).map(a => text(a.capabilities?.codexProfile) || text(a.label)).concat((state.registry?.accounts || []).filter(a => a.provider === provider).map(a => text(a.label)));
  }
  function takenClaude() {
    return accountsOf('claude').map(a => text(a.capabilities?.claudeProfileId)).filter(Boolean)
      .concat((state.registry?.trash || []).map(t => text(t.label)));
  }
  function startJob(provider, flow, job) {
    stopPolling(provider);
    state.flows[provider] = { ...flow, step: 'job', job, busy: false, error: null };
    changed();
    if (!jobFinished(job)) timers[provider] = schedule(() => pollJob(provider), JOB_POLL_MS);
    else if (job.state === 'succeeded') void reload();
  }
  async function pollJob(provider) {
    delete timers[provider];
    const flow = state.flows[provider];
    if (!flow?.job?.id) return;
    try {
      const { payload } = await call(requests.job(flow.job.id));
      if (state.flows[provider] !== flow && state.flows[provider]?.job?.id !== flow.job.id) return;
      const job = payload && typeof payload === 'object' ? payload : flow.job;
      state.flows[provider] = { ...state.flows[provider], job };
      changed();
      if (jobFinished(job)) {
        if (job.state === 'succeeded') {
          toast('ok', flow.type === 'job-again' ? `${label(provider)}: signed in again` : `${text(job.profileName) || label(provider)} added`, job.result?.email ? `Signed in as ${job.result.email}.` : 'Its first reading arrives with the next refresh.');
          void reload();
        }
        return;
      }
    } catch (error) {
      if (error?.status === 404) {
        state.flows[provider] = { ...state.flows[provider], job: { ...flow.job, state: 'failed', error: { code: 'server_restarted' } } };
        changed();
        return;
      }
      // a passing network failure: keep polling
    }
    if (state.flows[provider]?.job?.id === flow.job.id) timers[provider] = schedule(() => pollJob(provider), JOB_POLL_MS);
  }
  /** A 202 { job } or a 200 { guide } from Add or Sign in again opens the matching flow. */
  async function followCreatedJob(provider, answer, base) {
    if (!cancelledFlows.delete(base.serial)) return followAnswer(provider, answer, base);
    const job = answer?.payload?.job;
    if (!job?.id) return true;
    try {
      const { payload } = await call(requests.cancelJob(job.id));
      if (payload?.state === 'verifying') startJob(provider, base, payload);
      else dismissedJobs.add(job.id);
    } catch (error) {
      if (error?.status !== 404) { startJob(provider, base, job); fail(error, { provider }); }
    }
    return true;
  }
  function followAnswer(provider, answer, base) {
    if (answer?.payload?.job) { startJob(provider, base, answer.payload.job); return true; }
    if (answer?.payload?.guide) { setFlow(provider, { type: 'guide', accountId: base.accountId, guide: answer.payload.guide }); return true; }
    return false;
  }

  async function begin(provider) {
    if (provider === 'claude') { setFlow('claude', { type: 'claude-add', step: 'name', name: suggestName('claude', takenClaude()) }); return; }
    if (KEY_PROVIDERS.includes(provider)) return addKey(provider);
    if (['codex', 'muse', 'antigravity'].includes(provider)) {
      setFlow(provider, { type: 'job-add', step: 'name', name: suggestName(provider, takenProfiles(provider)) });
    }
  }
  function addKey(provider) {
    const second = accountsOf(provider).some(a => !/console/i.test(text(a.message)) && !String(a.id).startsWith('plan-'));
    setFlow(provider, { type: 'key-add', step: 'key', second });
  }
  async function signInAgain(id, flowBase = null) {
    const provider = providerOf(id);
    const base = flowBase || { type: 'job-again', accountId: id, email: nameOf(id) };
    state.busyAct = `signin-again:${id}`; changed();
    try {
      const answer = await call(requests.signInAgain(id));
      if (!followAnswer(provider, answer, base)) toast('info', `${label(provider)}`, 'Nothing to do for this account.');
    } catch (error) {
      if (openAntigravityTerminal(id, error)) { /* flow set and toast fired inside */ }
      else if (!(await adoptRunning(provider, error))) fail(error, { provider, what: 'signin-again' });
    } finally { state.busyAct = ''; changed(); }
  }
  /**
   * Antigravity signs in on Ubuntu, outside the browser: its terminal command opens as a
   * persistent flow under the section, since a vanishing toast alone read as "does nothing".
   * The toast still fires unchanged to announce it. The panel then watches the inventory for
   * the completed import, so the row updates as soon as the terminal command saves.
   * Returns whether it handled the error.
   */
  function openAntigravityTerminal(id, error) {
    if (providerOf(id) !== 'antigravity' || error?.payload?.code !== 'preflight_failed') return false;
    const command = terminalCommand(error.payload);
    if (!command) return false;
    setFlow('antigravity', { type: 'terminal', step: 'run', accountId: id, email: nameOf(id), command, terminalBaseline: undefined, terminalExpired: false });
    fail(error, { provider: 'antigravity', what: 'signin-again' });
    void watchTerminal('antigravity', state.flows.antigravity.serial);
    return true;
  }
  /** Baseline the profile's verifiedAt, then poll until the import lands or the watch lapses. */
  async function watchTerminal(provider, serial) {
    stopPolling(provider);
    const startedAt = now();
    try {
      const { payload } = await call(requests.agyProfiles());
      const flow = state.flows[provider];
      if (!flow || flow.serial !== serial || flow.type !== 'terminal') return;
      const baseline = terminalVerifiedAt(payload, flow.accountId);
      state.flows[provider] = { ...flow, terminalBaseline: baseline === undefined ? null : baseline };
      changed();
    } catch (error) {
      // a passing failure: the first poll sets the baseline instead
    }
    const flow = state.flows[provider];
    if (flow && flow.serial === serial && flow.type === 'terminal') {
      timers[provider] = schedule(() => pollTerminal(provider, serial, startedAt), TERMINAL_POLL_MS);
    }
  }
  async function pollTerminal(provider, serial, startedAt) {
    delete timers[provider];
    const flow = state.flows[provider];
    if (!flow || flow.serial !== serial || flow.type !== 'terminal') return;
    if (now() - startedAt >= TERMINAL_WATCH_MS) {
      state.flows[provider] = { ...flow, terminalExpired: true };
      changed();
      return;
    }
    try {
      const { payload } = await call(requests.agyProfiles());
      const current = state.flows[provider];
      if (!current || current.serial !== serial || current.type !== 'terminal') return;
      const verifiedAt = terminalVerifiedAt(payload, current.accountId);
      if (current.terminalBaseline === undefined) {
        state.flows[provider] = { ...current, terminalBaseline: verifiedAt === undefined ? null : verifiedAt };
        changed();
      } else if (verifiedAt !== undefined && verifiedAt !== (current.terminalBaseline === null ? undefined : current.terminalBaseline)) {
        const who = text(current.email);
        toast('ok', `${label(provider)}: signed in again`, who ? `Signed in as ${who}. Its row is fresh.` : 'Its row is fresh.');
        closeFlow(provider);
        void reload();
        return;
      }
    } catch (error) {
      // a passing network failure: keep polling
    }
    const again = state.flows[provider];
    if (again && again.serial === serial && again.type === 'terminal') {
      timers[provider] = schedule(() => pollTerminal(provider, serial, startedAt), TERMINAL_POLL_MS);
    }
  }
  /** Footer "Sign in" of an app or browser-session provider: add its one account first when it has none. */
  async function sessionSignIn(provider) {
    const existing = accountsOf(provider)[0] || (state.registry?.accounts || []).find(a => a.provider === provider);
    if (existing) return signInAgain(existing.id, { type: 'job-again', accountId: existing.id, email: nameOf(existing.id) });
    state.busyAct = `session-signin:${provider}`; changed();
    try {
      const { payload } = await call(requests.addSession(provider));
      const id = payload?.account?.id;
      await reload();
      if (id) { state.busyAct = ''; await signInAgain(id, { type: 'job-again', accountId: id, email: label(provider) }); }
    } catch (error) { fail(error, { provider }); }
    finally { state.busyAct = ''; changed(); }
  }

  async function submit(provider, input, extra) {
    const flow = state.flows[provider];
    if (!flow || flow.busy) return;
    const put = patch => { if (state.flows[provider] === flow || state.flows[provider]?.serial === flow.serial) { state.flows[provider] = { ...state.flows[provider], ...patch }; changed(); } };
    // the code a supervised sign-in asks for
    if (flow.step === 'job' && flow.job?.state === 'awaiting_code') {
      const code = String(input || '').trim();
      if (!code) { put({ error: { title: 'Paste the code first.', body: '' } }); return; }
      put({ busy: true, error: null });
      try { const { payload } = await call(requests.submitCode(flow.job.id, code)); put({ busy: false, job: payload || flow.job }); stopPolling(provider); timers[provider] = schedule(() => pollJob(provider), JOB_POLL_MS); }
      catch (error) { put({ busy: false, error: errorText(error, { provider }) }); }
      return;
    }
    if (flow.type === 'job-add' && flow.step === 'name') {
      const name = String(input || '').trim();
      const problem = profileNameProblem(name, takenProfiles(provider), provider);
      if (problem) { put({ name, error: { title: problem, body: '' } }); return; }
      put({ name, busy: true, error: null });
      try {
        const answer = await call(provider === 'codex' ? requests.addCodex(name) : requests.addSupervised(provider, name));
        if (!(await followCreatedJob(provider, answer, { ...flow, name }))) put({ busy: false });
      } catch (error) {
        if (cancelledFlows.delete(flow.serial)) return;
        if (await adoptRunning(provider, error)) return;
        put({ busy: false, error: errorText(error, { provider, name }) });
      }
      return;
    }
    if (flow.type === 'claude-add' && flow.step === 'name') {
      const id = String(input || '').trim();
      const problem = claudeIdProblem(id, takenClaude());
      if (problem) { put({ name: id, error: { title: problem, body: '' } }); return; }
      put({ name: id, step: 'email', error: null });
      return;
    }
    if (flow.type === 'claude-add' && flow.step === 'email') {
      const email = String(input || '').trim();
      const problem = claudeEmailProblem(email);
      if (problem) { put({ accountEmail: email, error: { title: problem, body: '' } }); return; }
      put({ accountEmail: email, step: 'host', error: null });
      return;
    }
    if ((flow.type === 'key-add' || flow.type === 'key-replace') && flow.step === 'key') {
      const key = String(input || '');
      const problem = keyProblem(key);
      if (problem) { put({ error: { title: problem, body: '' } }); return; }
      put({ step: 'checking', busy: true, error: null });
      try {
        const { payload } = await call(flow.type === 'key-replace' ? requests.replaceKey(flow.accountId, key) : requests.addKey(provider, key, text(extra).trim()));
        put({ step: 'done', busy: false, result: { check: payload?.check, account: payload?.account } });
        const last4 = text(payload?.account?.credential?.last4);
        toast('ok', flow.type === 'key-replace' ? `${label(provider)} key replaced` : `${label(provider)} key stored`, last4 ? `It ends in ${last4}; the key itself is never shown again.` : 'The key itself is never shown again.');
        void reload();
      } catch (error) { put({ step: 'key', busy: false, error: errorText(error, { provider, what: flow.type === 'key-replace' ? 'replace' : 'add' }) }); }
      return;
    }
    if (flow.type === 'web-session' && flow.step === 'paste') {
      const cookie = String(input || '').trim();
      const problem = webSessionProblem(cookie, flow.surface);
      if (problem) { put({ error: { title: problem, body: '' } }); return; }
      const body = flow.surface === 'qwen'
        ? { cookie, region: flow.region || 'intl' }
        : flow.surface === 'opencode-wallet'
          ? { cookie, accountId: flow.accountId }
          : { cookie };
      put({ step: 'checking', busy: true, error: null });
      try {
        const { payload } = await call(requests.saveWebSession(flow.surface, body));
        pendingWebSecrets.delete(provider);
        put({ step: 'done', busy: false, result: { check: payload?.check || 'ok', session: payload?.session || null } });
        toast('ok', `${label(provider)} session saved`, 'Stored privately on the dashboard computer and never shown again.');
        void reload();
      } catch (error) {
        const code = text(error?.payload?.code);
        if (code === 'choose_workspace' && Array.isArray(error?.payload?.workspaces) && error.payload.workspaces.length) {
          pendingWebSecrets.set(provider, cookie);
          put({ step: 'choose', busy: false, choiceKind: 'workspace', choices: error.payload.workspaces, error: null });
          return;
        }
        if (code === 'choose_team' && Array.isArray(error?.payload?.teams) && error.payload.teams.length) {
          pendingWebSecrets.set(provider, cookie);
          put({ step: 'choose', busy: false, choiceKind: 'team', choices: error.payload.teams, error: null });
          return;
        }
        pendingWebSecrets.delete(provider);
        put({ step: 'paste', busy: false, error: errorText(error, { provider }) });
      }
      return;
    }
    if (flow.type === 'purge' && flow.step === 'type') {
      await commitPurge(provider, input);
    }
    if (flow.type === 'remove-email' && flow.step === 'type') {
      await commitRemoveEmail(provider, input);
    }
  }
  function openPasteSession(value) {
    const raw = String(value ?? '');
    const account = accountOf(raw);
    const provider = WEB_SESSION_SURFACES[raw] ? raw : account?.provider || providerOf(value);
    const surface = WEB_SESSION_SURFACES[provider];
    if (!surface) return;
    pendingWebSecrets.delete(provider);
    // A provider word opens an unbound paste; a row id binds the session to that account.
    setFlow(provider, { type: 'web-session', step: 'paste', surface, region: 'intl', accountId: account ? raw : null });
  }
  async function removeWallet(accountId) {
    const account = accountOf(accountId);
    if (!account) return;
    const provider = account.provider || providerOf(accountId);
    const surface = WEB_SESSION_SURFACES[provider];
    if (!surface) return;
    try {
      const { payload } = await call(requests.deleteWebSession(surface, accountId));
      toast(payload?.deleted ? 'ok' : 'info', `${label(provider)} wallet session removed`, payload?.deleted ? 'The API key is unchanged.' : 'There was no saved session to remove.');
      void reload();
    } catch (error) {
      toast('error', `${label(provider)} wallet session could not be removed`, errorText(error, { provider }));
    }
  }
  function setWebSessionRegion(value) {
    const [provider = '', region = ''] = String(value ?? '').split(':');
    const flow = state.flows[provider];
    if (!flow || flow.type !== 'web-session' || flow.surface !== 'qwen' || !['intl', 'cn'].includes(region) || flow.busy) return;
    state.flows[provider] = { ...flow, region, error: null };
    changed();
  }
  async function pickWebSessionChoice(value) {
    const idx = String(value ?? '').indexOf(':');
    if (idx < 1) return;
    const provider = String(value).slice(0, idx);
    const choiceId = String(value).slice(idx + 1);
    const flow = state.flows[provider];
    if (!flow || flow.type !== 'web-session' || flow.step !== 'choose' || flow.busy || !choiceId) return;
    const cookie = pendingWebSecrets.get(provider);
    const put = patch => { if (state.flows[provider]?.serial === flow.serial) { state.flows[provider] = { ...state.flows[provider], ...patch }; changed(); } };
    if (!cookie) {
      put({ step: 'paste', busy: false, error: { title: 'Paste the session cookie again.', body: 'The pasted cookie was cleared for safety.' } });
      return;
    }
    const body = flow.choiceKind === 'team'
      ? { cookie, teamId: choiceId }
      : { cookie, workspaceId: choiceId, ...(flow.surface === 'opencode-wallet' ? { accountId: flow.accountId } : {}) };
    put({ step: 'checking', busy: true, error: null });
    try {
      const { payload } = await call(requests.saveWebSession(flow.surface, body));
      pendingWebSecrets.delete(provider);
      put({ step: 'done', busy: false, result: { check: payload?.check || 'ok', session: payload?.session || null } });
      toast('ok', `${label(provider)} session saved`, 'Stored privately on the dashboard computer and never shown again.');
      void reload();
    } catch (error) {
      pendingWebSecrets.delete(provider);
      put({ step: 'paste', busy: false, error: errorText(error, { provider }) });
    }
  }
  async function cancelFlow(provider) {
    const flow = state.flows[provider];
    if (!flow) return;
    const job = flow.job;
    if (flow.busy && !job && flow.type === 'job-add') cancelledFlows.add(flow.serial);
    if (job?.id && !jobFinished(job)) {
      try {
        const { payload } = await call(requests.cancelJob(job.id));
        // a login being installed cannot be stopped half-way: keep following it
        if (payload?.state === 'verifying') { state.flows[provider] = { ...flow, job: payload }; changed(); toast('info', 'Finishing the sign-in', 'It was already approved, so it finishes saving first.'); return; }
        toast('info', 'Sign-in cancelled', 'Nothing was saved.');
      } catch (error) { if (error?.status !== 404) { fail(error, { provider }); return; } }
    }
    closeFlow(provider);
  }
  async function retry(provider) {
    const flow = state.flows[provider];
    if (!flow) return;
    if (flow.type === 'job-again') { closeFlow(provider); await signInAgain(flow.accountId, { type: 'job-again', accountId: flow.accountId, email: flow.email }); return; }
    if (flow.type === 'job-add') setFlow(provider, { type: 'job-add', step: 'name', name: flow.name || suggestName(provider, takenProfiles(provider)) });
  }
  async function recheck(id, inFlow = false) {
    const provider = providerOf(id);
    state.busyAct = `recheck:${id}`;
    if (inFlow && state.flows[provider]) state.flows[provider] = { ...state.flows[provider], busy: true, error: null };
    changed();
    try {
      const platform = provider === 'claude' ? state.flows[provider]?.host : undefined;
      const { payload } = await call(requests.recheck(id, platform ? { platform } : undefined));
      const account = payload?.account;
      const found = account && ['ok', 'cached'].includes(account.status);
      if (inFlow && state.flows[provider]) {
        state.flows[provider] = { ...state.flows[provider], busy: false, checked: true, found: !!found,
          error: found ? null : { title: 'No session found yet', body: `${account ? statusWord(account) : 'No reading'}. Sign in there, then re-check.` } };
      } else if (found) toast('ok', `${label(provider)} re-checked`, 'Session found; readings continue on the refresh interval.');
      else toast('info', `${label(provider)} re-checked`, `${account ? statusWord(account) : 'No reading'}. Sign in, then re-check.`);
      void reload();
    } catch (error) {
      if (inFlow && state.flows[provider]) state.flows[provider] = { ...state.flows[provider], busy: false, error: errorText(error, { provider }) };
      else fail(error, { provider }, error?.payload?.code === 'rate_limited' ? 'info' : 'err');
    } finally { state.busyAct = ''; changed(); }
  }
  async function openApp(provider, platform) {
    const flow = state.flows[provider];
    if (!flow?.accountId || !['mac', 'windows'].includes(platform)) return;
    state.busyAct = `open:${provider}:${platform}`; changed();
    try { await call(requests.openApp(flow.accountId, platform)); toast('info', `Opening ${label(provider)} on ${platform === 'mac' ? 'the Mac' : 'Windows'}`, 'Sign in there, then re-check.'); }
    catch (error) { fail(error, { provider }); }
    finally { state.busyAct = ''; changed(); }
  }
  /** Claude Add's host choice: create the profile, then open it where the user will sign in. */
  async function createClaude(host) {
    const flow = state.flows.claude;
    if (!flow || flow.type !== 'claude-add' || flow.step !== 'host' || flow.busy) return;
    if (host !== 'mac' && host !== 'windows') return;
    const id = String(flow.name || '').trim();
    const email = String(flow.accountEmail || '').trim();
    state.flows.claude = { ...flow, host, step: 'creating', busy: true, error: null };
    changed();
    try {
      await call(requests.addClaude(id, undefined, email));
    } catch (error) {
      const current = state.flows.claude;
      if (current && current.type === 'claude-add') {
        state.flows.claude = { ...current, step: 'host', busy: false, error: errorText(error, { provider: 'claude', name: id }) };
        changed();
      }
      return;
    }
    let opened = false;
    try {
      await call(requests.openClaude(id, host));
      opened = true;
    } catch (error) {
      fail(error, { provider: 'claude' });
    }
    const current = state.flows.claude;
    if (!current || current.type !== 'claude-add') return;
    state.flows.claude = { ...current, step: 'created', busy: false, accountId: `claude:${id}`, opened, checked: false, found: false, error: null };
    changed();
    if (opened) toast('ok', `Claude profile ${id} created`, 'Sign in in the Claude window that just opened.');
    void reload();
  }
  /** The created step's retry when the automatic open failed. */
  async function openClaudeAgain() {
    const flow = state.flows.claude;
    if (!flow || flow.type !== 'claude-add' || flow.step !== 'created' || flow.busy) return;
    const id = String(flow.name || '').trim();
    const host = flow.host === 'windows' ? 'windows' : 'mac';
    state.flows.claude = { ...flow, busy: true, error: null };
    changed();
    try {
      await call(requests.openClaude(id, host));
      const current = state.flows.claude;
      if (current && current.type === 'claude-add') {
        state.flows.claude = { ...current, busy: false, opened: true };
        changed();
      }
      toast('ok', `Claude profile ${id} opened`, 'Sign in in the Claude window that just opened.');
    } catch (error) {
      const current = state.flows.claude;
      if (current && current.type === 'claude-add') {
        state.flows.claude = { ...current, busy: false, error: errorText(error, { provider: 'claude' }) };
        changed();
      }
    }
  }

  // ------------------------------------------------------------ remove and restore (two calls, one confirmation)
  async function askRemove(id) {
    state.lines[id] = { kind: 'asking' }; changed();
    try {
      const { payload } = await call(requests.removeAsk(id));
      const c = payload?.confirmation;
      if (!c?.token) throw Object.assign(new Error('no confirmation'), { status: 500 });
      // a default Claude profile removes only after its account email is typed: the typed flow
      if (c.expectsTyped === 'email') {
        delete state.lines[id];
        setFlow(providerOf(id), { type: 'remove-email', step: 'type', accountId: id, name: nameOf(id), token: c.token, effects: Array.isArray(c.effects) ? c.effects : [] });
        changed();
        return;
      }
      state.lines[id] = { kind: 'confirm', token: c.token, effects: Array.isArray(c.effects) ? c.effects : [] };
    } catch (error) {
      const code = error?.payload?.code;
      if (REFUSALS.has(code)) state.lines[id] = { kind: 'refused', code };
      else { delete state.lines[id]; fail(error, { provider: providerOf(id) }); }
    }
    changed();
  }
  async function commitRemove(id) {
    const line = state.lines[id];
    if (line?.kind !== 'confirm') return;
    const provider = providerOf(id), who = nameOf(id);
    state.lines[id] = { ...line, kind: 'removing' }; changed();
    try {
      const { payload } = await call(requests.removeCommit(id, line.token));
      delete state.lines[id];
      const purge = Date.parse(payload?.purgeAfter);
      // The discover entry's removal deletes no key; it stops reading the stored keys no account names (N2).
      const entry = (state.registry?.accounts || []).find(account => account?.id === id);
      const discoversStoredKeys = provider === 'opencode-go' && entry?.credential?.kind === 'discover';
      const discoveredKey = provider === 'opencode-go' && entry?.credential?.kind === 'stored-key';
      toast('ok', `Removed ${who}`, payload?.trashId
        ? `Its Claude data is in the trash on Mac and Windows${Number.isFinite(purge) ? ` until ${dayFmt.format(new Date(purge))}` : ''}; Restore brings it back.`
        : discoversStoredKeys ? 'Stopped reading every stored key no account names; no stored key was deleted.'
        : discoveredKey ? 'The discovered key is hidden here; the other app keeps its key.'
        : KEY_PROVIDERS.includes(provider) ? 'The stored key was deleted from the dashboard computer.' : `${label(provider)} no longer reads it.`);
      await reload();
    } catch (error) {
      const code = error?.payload?.code;
      if (REFUSALS.has(code)) state.lines[id] = { kind: 'refused', code };
      else { delete state.lines[id]; fail(error, { provider }); if (code === 'confirmation_stale' || code === 'unknown_account') void reload(); }
    }
    changed();
  }
  async function askRestore(trashId) {
    const key = `trash:${trashId}`;
    state.lines[key] = { kind: 'asking' }; changed();
    try {
      const { payload } = await call(requests.restoreAsk(trashId));
      const c = payload?.confirmation;
      if (!c?.token) throw Object.assign(new Error('no confirmation'), { status: 500 });
      state.lines[key] = { kind: 'confirm', token: c.token, effects: Array.isArray(c.effects) ? c.effects : [] };
    } catch (error) { delete state.lines[key]; fail(error, { provider: 'claude' }); if (error?.payload?.code === 'unknown_trash') void loadRegistry(); }
    changed();
  }
  async function commitRestore(trashId) {
    const key = `trash:${trashId}`;
    const line = state.lines[key];
    if (line?.kind !== 'confirm') return;
    const entry = (state.registry?.trash || []).find(t => t.trashId === trashId);
    state.lines[key] = { ...line, kind: 'removing' }; changed();
    try {
      await call(requests.restoreCommit(trashId, line.token));
      delete state.lines[key];
      toast('ok', `Restored ${text(entry?.label) || 'the Claude profile'}`, 'Its data is back on Mac and Windows and it is listed again.');
      await reload();
    } catch (error) { delete state.lines[key]; fail(error, { provider: 'claude' }); void loadRegistry(); }
    changed();
  }
  /** A default Claude profile: commit its removal with the typed account email. */
  async function commitRemoveEmail(provider, typed) {
    const flow = state.flows[provider];
    if (!flow || flow.type !== 'remove-email' || flow.busy) return;
    const confirm = String(typed || '').trim();
    const put = patch => { if (state.flows[provider]?.serial === flow.serial) { state.flows[provider] = { ...state.flows[provider], ...patch }; changed(); } };
    if (!confirm) { put({ error: { title: 'Type the account email first.', body: '' } }); return; }
    const who = text(flow.name) || 'this account';
    put({ busy: true, error: null });
    try {
      const { payload } = await call(requests.removeCommit(flow.accountId, flow.token, confirm));
      closeFlow(provider);
      const purge = Date.parse(payload?.purgeAfter);
      toast('ok', `Removed ${who}`, payload?.trashId
        ? `Its Claude data is in the trash on Mac and Windows${Number.isFinite(purge) ? ` until ${dayFmt.format(new Date(purge))}` : ''}; Restore brings it back.`
        : 'It is no longer read here.');
      await reload();
    } catch (error) {
      if (error?.payload?.code === 'invalid_body') put({ busy: false, error: { title: 'That email does not match this account.', body: 'Type it exactly as the row shows it.' } });
      else { put({ busy: false, error: errorText(error, { provider }) }); if (error?.payload?.code === 'confirmation_stale' || error?.payload?.code === 'unknown_account') void reload(); }
    }
  }
  /** Delete now: ask for the confirmation, then open the typed-DELETE flow under Claude. */
  async function askPurge(trashId) {
    const entry = (state.registry?.trash || []).find(t => t.trashId === trashId);
    const label = text(entry?.label) || 'this profile';
    setFlow('claude', { type: 'purge', step: 'asking', trashId, label });
    try {
      const { payload } = await call(requests.purgeAsk(trashId));
      const c = payload?.confirmation;
      if (!c?.token) throw Object.assign(new Error('no confirmation'), { status: 500 });
      setFlow('claude', { type: 'purge', step: 'type', trashId, label, token: c.token, effects: Array.isArray(c.effects) ? c.effects : [] });
    } catch (error) {
      closeFlow('claude');
      fail(error, { provider: 'claude' });
      if (error?.payload?.code === 'unknown_trash') void loadRegistry();
    }
  }
  async function commitPurge(provider, typed) {
    const flow = state.flows[provider];
    if (!flow || flow.type !== 'purge' || flow.busy) return;
    const confirm = String(typed || '').trim();
    const put = patch => { if (state.flows[provider]?.serial === flow.serial) { state.flows[provider] = { ...state.flows[provider], ...patch }; changed(); } };
    if (!confirm) { put({ error: { title: 'Type DELETE first.', body: '' } }); return; }
    put({ busy: true, error: null });
    try {
      await call(requests.purgeCommit(flow.trashId, flow.token, confirm));
      put({ step: 'done', busy: false });
      toast('ok', `Deleted ${text(flow.label) || 'the Claude profile'} for good`, 'Its Claude data is gone on Mac and Windows.');
      void reload();
    } catch (error) {
      if (error?.payload?.code === 'invalid_body') put({ busy: false, error: { title: 'Type DELETE exactly as shown.', body: '' } });
      else { put({ busy: false, error: errorText(error, { provider: 'claude' }) }); if (error?.payload?.code === 'unknown_trash' || error?.payload?.code === 'confirmation_stale') void loadRegistry(); }
    }
  }

  // ------------------------------------------------------------ the Dashboard sign-in block
  async function signOutOthers() {
    const s = state.signin;
    s.busy = 'others'; changed();
    try {
      const { payload } = await call(requests.revokeOthers());
      const n = Number.isInteger(payload?.signedOutBrowsers) ? payload.signedOutBrowsers : 0;
      toast('ok', n ? `Signed out ${n} other browser${n === 1 ? '' : 's'}` : 'No other browser was signed in', 'This browser and the paired trays stay signed in.');
    } catch (error) { fail(error); }
    finally { s.busy = ''; await loadSignin(); }
  }
  async function setNetwork(on) {
    const s = state.signin;
    s.busy = 'network'; changed();
    try {
      const { payload } = await call(requests.setNetwork(on));
      s.network = payload || s.network;
      try { await networkChanged(s.network); } catch {}
      toast('info', on ? 'Local network trusted' : 'Local network trust turned off',
        on ? 'Passwords, keys and sign-in codes may now cross your home network without encryption.'
          : 'Password changes, keys, sign-in codes and tray pairing now work only on the dashboard computer itself.');
    } catch (error) { fail(error); }
    finally { s.busy = ''; await loadSignin(); }
  }
  const LIFETIME_DAYS = [1, 7, 30, 90, 365];
  const LIFETIME_WORD = { 1: '1 day', 7: '7 days', 30: '30 days', 90: '90 days', 365: '1 year' };
  async function setLifetime(value) {
    const days = Number(value);
    if (!LIFETIME_DAYS.includes(days)) return;
    const s = state.signin;
    if (s.session && s.session.sessionLifetimeDays === days) return;
    s.busy = 'lifetime'; changed();
    try {
      const { payload } = await call(requests.sessionLifetime(days));
      if (s.session) s.session = { ...s.session, sessionTimeoutHours: payload?.hours ?? days * 24, sessionLifetimeDays: payload?.days ?? days };
      toast('info', `Sessions now last ${LIFETIME_WORD[days]}`, 'Browsers already signed in keep their own session; the new lifetime applies from the next sign-in.');
    } catch (error) { fail(error); }
    finally { s.busy = ''; changed(); }
  }
  /** Save only the changed preference fields; the page follows it without a reload. */
  async function savePrefs(next, note) {
    const p = state.prefs;
    p.busy = note; changed();
    try {
      const { payload } = await call(requests.patchPreferences(next));
      p.data = payload && typeof payload === 'object' ? payload : p.data;
      if (typeof p.data.timeZone === 'string') setDisplayTimeZone(p.data.timeZone);
      return true;
    } catch (error) { fail(error); return false; }
    finally { p.busy = ''; changed(); }
  }
  async function setTimeZone(zone) {
    const value = String(zone || '');
    if (!value || value.length > 64) return;
    const current = state.prefs.data;
    if (current?.timeZone === value) return;
    await savePrefs({ timeZone: value }, 'timezone');
  }
  async function toggleCleanupAuto(value) {
    if (!state.prefs.data || state.prefs.busy || !['true', 'false'].includes(value)) return;
    await savePrefs({ snapshotCleanup: { auto: value === 'true' } }, 'cleanup-auto');
  }
  async function cleanupNow() {
    const p = state.prefs;
    if (!p.data || p.cleanupBusy || p.busy) return;
    p.cleanupBusy = true; p.cleanupNote = ''; changed();
    try {
      const { payload } = await call(requests.cleanupSnapshots());
      const deleted = Number(payload?.deleted) || 0;
      const skipped = Number(payload?.skipped) || 0;
      const failed = Number(payload?.failed) || 0;
      const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`;
      p.cleanupNote = deleted === 0 && failed === 0
        ? 'Nothing to clean: every profile already keeps only its newest snapshots.'
        : `Deleted ${plural(deleted, 'older snapshot', 'older snapshots')}${skipped ? `, skipped ${plural(skipped, 'folder', 'folders')} that ${skipped === 1 ? 'was' : 'were'} not AAC snapshots` : ''}${failed ? `, ${plural(failed, 'target', 'targets')} unreachable` : ''}.`;
    } catch (error) { fail(error); }
    finally { p.cleanupBusy = false; changed(); }
  }
  async function addLogSource(v) {
    const current = state.prefs.data;
    if (!current || state.prefs.busy) return;
    // "tool\nhost\npath\nmapping-json?": the mapping JSON holds no raw newlines, and a path holding
    // one fails the absolute-path check below, so the split cannot smuggle a bad path through.
    // The Settings select sends the host's label ("Nas1"); an id ("nas1") works the same.
    const [tool = '', hostChoice = '', location = '', ...rest] = String(v ?? '').split('\n');
    const host = logSourceHostId(tool, hostChoice) || hostChoice;
    const json = rest.join('\n');
    let mapping;
    if (rest.length === 5 && tool === 'jsonl') {
      mapping = Object.fromEntries(LOG_SOURCE_MAPPING_KEYS.flatMap((key, i) => rest[i] || i < 2 ? [[key, rest[i]]] : []));
    } else if (json) {
      try { mapping = JSON.parse(json); } catch { mapping = null; }
      if (!mapping || typeof mapping !== 'object' || Array.isArray(mapping)) {
        state.prefs.logSourcesError = 'The field mapping is not valid JSON.';
        changed();
        return;
      }
    }
    const problem = logSourceProblem(tool, host, location, mapping);
    if (problem) { state.prefs.logSourcesError = problem; changed(); return; }
    const saved = Array.isArray(current.usageLogSources) ? current.usageLogSources : [];
    const sameMapping = (a, b) => {
      if (a === undefined || a === null) return b === undefined || b === null;
      if (b === undefined || b === null) return false;
      return ['timestamp', 'model', 'inputTokens', 'outputTokens', 'cost']
        .every(key => (a[key] ?? undefined) === (b[key] ?? undefined));
    };
    if (saved.some(entry => entry?.tool === tool && entry?.host === host && entry?.path === location && sameMapping(entry?.fieldMapping, mapping))) {
      state.prefs.logSourcesError = 'This location is already listed.';
      changed();
      return;
    }
    let id = '';
    do { id = `log-${Math.random().toString(36).slice(2, 10)}`; } while (saved.some(entry => entry?.id === id));
    state.prefs.logSourcesError = '';
    const source = mapping === undefined ? { id, tool, host, path: location } : { id, tool, host, path: location, fieldMapping: mapping };
    if (await savePrefs({ addUsageLogSource: source }, 'logsources')) {
      state.prefs.logSourcesNonce = (state.prefs.logSourcesNonce || 0) + 1;
      changed();
    }
  }
  async function removeLogSource(id) {
    if (!state.prefs.data || state.prefs.busy) return;
    state.prefs.logSourcesError = '';
    await savePrefs({ removeUsageLogSource: id }, 'logsources');
  }
  function togglePassword() {
    const pw = state.signin.pw;
    if (pw.busy) return;
    state.signin.pw = { ...blankPassword(), open: !pw.open, nonce: pw.nonce };
    strength({ ...passwordStrength(''), matches: false });
    changed();
  }
  function typingPassword(value) {
    const [next = '', confirm = ''] = String(value).split('\n');
    strength({ ...passwordStrength(next), matches: !!confirm && confirm === next });
  }
  async function changePassword(value) {
    const pw = state.signin.pw;
    if (pw.busy || !pw.open) return;
    const [current = '', next = '', confirm = '', others = '1'] = String(value).split('\n');
    const bad = passwordProblem({ current, next, confirm });
    if (bad) { state.signin.pw = { ...pw, field: bad[0], error: bad[1], nonce: pw.nonce + 1 }; changed(); return; }
    state.signin.pw = { ...pw, busy: true, field: '', error: '' }; changed();
    try {
      const { payload } = await call(requests.password(current, next, others !== '0'));
      state.signin.pw = { ...state.signin.pw, busy: false, done: true };
      const t = passwordChangedToast(payload, state.signin.devices || []);
      toast('ok', t.title, t.body, 7000);
      changed();
      schedule(() => { state.signin.pw = { ...blankPassword(), nonce: state.signin.pw.nonce }; strength({ ...passwordStrength(''), matches: false }); changed(); void loadSignin(); }, 1300);
    } catch (error) {
      const code = error?.payload?.code;
      const t = errorText(error);
      const field = code === 'wrong_password' || code === 'rate_limited' ? 'cur' : code === 'weak_password' || code === 'same_password' ? 'new' : 'form';
      state.signin.pw = { ...state.signin.pw, busy: false, field, error: [t.title, t.body].filter(Boolean).join('. ').replace(/\.\./g, '.'), nonce: state.signin.pw.nonce + 1 };
      changed();
    }
  }
  async function revokeDevice(id) {
    const s = state.signin;
    const device = (s.devices || []).find(d => d.id === id);
    s.busy = `revoke:${id}`; changed();
    try {
      await call(requests.revokeDevice(id));
      toast('ok', `${text(device?.name) || 'The tray'} signed out`, 'It shows its pairing screen until someone signs in on it again.');
    } catch (error) { fail(error); }
    finally { s.busy = ''; await loadSignin(); }
  }
  async function revokeAll() {
    const s = state.signin;
    s.busy = 'all'; changed();
    try { const t = revokeAllToast((await call(requests.revokeAll())).payload); toast('ok', t.title, t.body, 7000); }
    catch (error) { fail(error); }
    finally { s.busy = ''; await loadSignin(); }
  }

  // ------------------------------------------------------------ the action seam
  /** Returns true when the action was one of this controller's. */
  async function handle(action, value) {
    const v = String(value ?? '');
    switch (action) {
      case 'accounts-show': { const [p, mode] = v.split(':'); if (mode === 'show' || mode === 'hide') await setShown(p, mode === 'show'); return true; }
      case 'accounts-tray': { const [p, mode] = v.split(':'); if (mode === 'show' || mode === 'hide') await setTrayShown(p, mode === 'show'); return true; }
      // one account: "<account id>|show" or "<account id>|hide" (ids hold ':' but never '|')
      case 'account-show': { const [id, mode] = v.split('|'); if (mode === 'show' || mode === 'hide') await setAccountShown(id, mode === 'show'); return true; }
      case 'account-tray': { const [id, mode] = v.split('|'); if (mode === 'show' || mode === 'hide') await setAccountTrayShown(id, mode === 'show'); return true; }
      case 'account-rename': await renameAccount(v); return true;
      case 'add': await begin(v); return true;
      case 'add-key': if (KEY_PROVIDERS.includes(v)) addKey(v); return true;
      case 'replace-key': { const p = providerOf(v); if (KEY_PROVIDERS.includes(p)) setFlow(p, { type: 'key-replace', step: 'key', accountId: v }); return true; }
      case 'paste-session': openPasteSession(v); return true;
      case 'remove-wallet': await removeWallet(v); return true;
      case 'web-session-region': setWebSessionRegion(v); return true;
      case 'web-session-pick': await pickWebSessionChoice(v); return true;
      case 'signin-again': case 'signin': await signInAgain(v); return true;
      case 'session-signin': await sessionSignIn(v); return true;
      case 'recheck': await recheck(v); return true;
      case 'flow-submit': { const [p = '', input = '', extra = ''] = v.split('\n'); await submit(p, input, extra); return true; }
      case 'flow-cancel': await cancelFlow(v); return true;
      case 'flow-done': closeFlow(v); void reload(); return true;
      case 'flow-retry': await retry(v); return true;
      case 'flow-copy': {
        const code = text(state.flows[v]?.job?.verification?.userCode);
        const command = code ? '' : text(state.flows[v]?.command);
        const value = code || command;
        if (value) { const ok = await copy(value); toast(ok ? 'ok' : 'info', ok ? (code ? 'Code copied' : 'Command copied') : (code ? 'Copy the code by hand' : 'Copy the command by hand'), ok ? (code ? 'Paste it on the verification page.' : 'Run it on Ubuntu.') : 'This browser did not allow copying.'); }
        return true;
      }
      case 'flow-open-url': { const url = text(state.flows[v]?.job?.verification?.url); if (/^https:\/\//.test(url)) open(url); return true; }
      case 'flow-open-app': { const [p, platform] = v.split(':'); await openApp(p, platform); return true; }
      case 'flow-recheck': { const id = state.flows[v]?.accountId; if (id) await recheck(id, true); return true; }
      case 'claude-host': { const [, host] = v.split(':'); await createClaude(host); return true; }
      case 'claude-open': await openClaudeAgain(); return true;
      case 'remove': await askRemove(v); return true;
      case 'refuse': { const [id, code] = v.split('\n'); if (id && code) { state.lines[id] = { kind: 'refused', code }; changed(); } return true; }
      case 'line-cancel': delete state.lines[v]; delete state.lines[`trash:${v}`]; changed(); return true;
      case 'remove-commit': await commitRemove(v); return true;
      case 'restore': await askRestore(v); return true;
      case 'restore-commit': await commitRestore(v); return true;
      case 'purge': await askPurge(v); return true;
      case 'others-out': await signOutOthers(); return true;
      case 'network-off': await setNetwork(false); return true;
      case 'network-on': await setNetwork(true); return true;
      case 'session-lifetime': await setLifetime(v); return true;
      case 'time-zone': await setTimeZone(v); return true;
      case 'cleanup-auto': await toggleCleanupAuto(v); return true;
      case 'cleanup-now': await cleanupNow(); return true;
      case 'logsource-add': await addLogSource(v); return true;
      case 'logsource-remove': await removeLogSource(v); return true;
      case 'pw-toggle': togglePassword(); return true;
      case 'pw-typing': typingPassword(v); return true;
      case 'pw-submit': await changePassword(v); return true;
      case 'device-revoke': await revokeDevice(v); return true;
      case 'devices-revoke-all': await revokeAll(); return true;
      default: return false;
    }
  }
  function reset() {
    for (const p of Object.keys(timers)) stopPolling(p);
    dismissedJobs.clear();
    pendingWebSecrets.clear();
    state.registry = null; state.flows = {}; state.lines = {}; state.busyAct = ''; state.visPending = [];
    state.signin = { session: null, devices: null, devicesError: false, network: null, pw: blankPassword(), busy: '' };
  }
  return { state, handle, loadRegistry, loadSignin, loadPrefs, loadAll, migrateLocalHidden, reset, pollJob, applyVisibility };
}
