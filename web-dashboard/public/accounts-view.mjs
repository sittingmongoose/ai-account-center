import { HOST_IDS, HOST_LABELS, hostIcon } from './computers.mjs';
// Accounts & Settings view model, version 2 (Daylight Atlas, c-daylight-atlas/app-accounts.js and app-auth.js).
// Pure functions from the public API DTOs to the JSON that src/accounts.rs writes into the AcData global
// (ui/pages/accounts/ac-data.slint). Every label, every enabled or "coming" decision and every truthfulness rule
// lives here and is covered by tests/accounts-view.test.mjs; Slint only lays out and animates it.
//
// What a control may do comes from the server: `providers[]` (signIn, capabilities) in the dashboard response,
// and per account `actions` and `removeRefusal` in GET /api/accounts/registry. A control is "coming" only where
// the server has no flow for it yet (`not_implemented`, or a route that does not exist on this server); any other
// reason it is off is said in plain words. Nothing here ever shows an example value as real data.
import { PROVIDER_REGISTRY, accountName, dashboardViewModel, platformLabel, hostLabel, planLabel, relative, run, statusWord, duration, claudeSignInNeeded, updateTotal, isCatalogPending } from './view-model.mjs';
import { unavailableText, jobErrorText, PROVIDER_LABELS } from './account-actions.mjs';
import { strength as passwordStrength } from './auth-view.mjs';
import { lazyFormat } from './time-format.mjs';
import { antigravityView } from './antigravity-data.mjs';
import { transportOf, transportNote, TRANSPORT_TEXT, TRUSTED_NOTE } from './transport.mjs';
export { transportOf, transportNote, TRUSTED_NOTE };

export const ACCOUNTS_VIEW_VERSION = 4;

/** Server routes the page binds; `true` once the route exists on the round-2 base (kept for the docs and tests). */
export const LIVE = Object.freeze({
  openClaude: true,          // POST /api/claude/desktop-profiles/:id/open
  refreshInterval: true,     // PUT /api/accounts/settings
  add: true,                 // POST /api/accounts/add (per provider: providers[].capabilities.add)
  signInAgain: true,         // POST /api/accounts/:id/signin-again
  replaceKey: true,          // PUT /api/accounts/:id/key
  remove: true,              // POST /api/accounts/:id/remove (confirmation token)
  restore: true,             // POST /api/accounts/trash/:trashId/restore (confirmation token)
  purgeNow: true,            // POST /api/accounts/trash/:trashId/purge (token + typed DELETE)
  openApp: true,             // POST /api/accounts/:id/open (Cursor)
  recheck: true,             // POST /api/accounts/:id/recheck
  visibilityServer: true,    // PUT /api/accounts/visibility
  passwordChange: true,      // POST /api/auth/password
  otherBrowsers: true,       // GET /api/auth/session, POST /api/auth/sessions/revoke-others
  devices: true,             // GET /api/auth/devices, DELETE /api/auth/devices/:id, POST /api/auth/devices/revoke-all
  network: true,             // GET and PUT /api/auth/network
});

/**
 * Per provider: how it signs in (the section's kind line and the rows' source column), its row action slots
 * and the footer's how-to line. `slots` and `actsMin` keep every row's actions in fixed, aligned columns.
 * Qwen is a browser session, never an API key. Each OpenCode Go account pastes its own console
 * wallet session from its row; the balance shows inside that card (CONTRACT-registry-lifecycle 7).
 */
export const ACCOUNT_KINDS = {
  claude: { kind: 'desktop', kindLabel: 'Desktop profile', icon: 'laptop', src: 'Claude desktop profile', slots: 3, actsMin: 206,
    how: 'Each account is its own Claude desktop profile; open it on Mac or Windows to sign in.' },
  codex: { kind: 'device', kindLabel: 'Device-code sign-in', icon: 'code', src: 'Codex CLI device login', slots: 2, actsMin: 156,
    how: 'Device-code sign-in: approve a short code in any browser.' },
  antigravity: { kind: 'cli', kindLabel: 'Supervised CLI login', icon: 'terminal', src: 'Antigravity CLI, supervised', slots: 2, actsMin: 156,
    how: 'The dashboard host runs and supervises the CLI login.' },
  cursor: { kind: 'app', kindLabel: 'Desktop app session', icon: 'app-window', src: 'Cursor desktop app', slots: 2, actsMin: 150,
    how: 'Sign in inside Cursor on any computer the dashboard reads. Re-check uses whichever of those computers is signed in.' },
  muse: { kind: 'app', kindLabel: 'Device-code sign-in', icon: 'app-window', src: 'Muse Code session', slots: 2, actsMin: 150,
    how: 'Device-code sign-in on the Mac; then Sync in the Brave extension for quota.' },
  'kimi-code': { kind: 'apikey', kindLabel: 'API key', icon: 'key', src: 'API key', slots: 2, actsMin: 156,
    how: 'Usage is read with an API key.' },
  qwen: { kind: 'browser', kindLabel: 'Console session by browser extension', icon: 'globe', src: 'Console session', slots: 2, actsMin: 156,
    how: 'Packs and plan come from the Qwen console session that the browser extension syncs.' },
  zai: { kind: 'apikey', kindLabel: 'API key', icon: 'key', src: 'API key', slots: 2, actsMin: 156,
    how: 'Usage is read with an API key.' },
  'opencode-go': { kind: 'apikey', kindLabel: 'API key', icon: 'key', src: 'API key', slots: 2, actsMin: 156,
    how: 'Paste a console session on a key’s row for its wallet balance.' },
  mistral: { kind: 'apikey', kindLabel: 'API key', icon: 'key', src: 'API key', slots: 2, actsMin: 156,
    how: 'Usage is read with the Mistral Vibe key: the monthly Vibe budget and API budget.' },
};
/** Providers with their own sign-in flows sit in the first column on ultra-wide screens. */
const COL_A = ['claude', 'codex', 'antigravity'];

const finite = value => typeof value === 'number' && Number.isFinite(value);
const validDate = value => typeof value === 'string' && Number.isFinite(Date.parse(value));
const text = value => typeof value === 'string' ? value : '';
const STALE_MS = 30 * 60_000;
const dateTime = lazyFormat({ month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' });
const dayFmt = lazyFormat({ month: 'short', day: 'numeric' });
const clockFmt = lazyFormat({ hour: 'numeric', minute: '2-digit' });
const article = word => /^[aeiou]/i.test(word) ? 'an' : 'a';
const hasOpenCodeWallet = account => Array.isArray(account?.windows) && account.windows.some(w => w?.key === 'zen-balance');
/** A pasted console session is stored for this account, even when its card shows no Wallet line (another workspace, not prepaid). */
const hasOpenCodeWalletSession = account => hasOpenCodeWallet(account) || account?.capabilities?.openCodeWalletSession === true;
const providerLabel = id => PROVIDER_LABELS[id] || PROVIDER_REGISTRY.find(row => row.id === id)?.label || id;

// ---------------------------------------------------------------- actions
/**
 * One fixed action slot. kind: button | icon | quiet | empty. style: Button kinds. `refused` draws the
 * control dimmed but keeps it clickable: the click opens the reason under the row instead of calling the server.
 * `probe` names the control for the end-to-end harness (it is only reported while the page runs with ?e2e).
 */
export function action(fields = {}) {
  return { kind: 'button', act: '', value: '', label: '', icon: '', platform: '', style: 'default', enabled: false, coming: false, refused: false, busy: false, tip: '', probe: '', span: 1, ...fields };
}
const coming = (fields, tip) => action({ ...fields, enabled: false, coming: true, tip });

/** The server's facts for one provider (`providers[]` in the dashboard response), or null on an older server. */
function providerEntry(data, id) {
  return Array.isArray(data?.providers) ? data.providers.find(entry => entry?.id === id) || null : null;
}
/**
 * Whether a provider-level action is live, and if not, why. kind: add | signInAgain | replaceKey | remove | recheck.
 * Returns { live, coming, reason }.
 */
export function gate(entry, kind, provider) {
  if (!entry) return { live: false, coming: true, reason: 'This server does not list what this provider can do yet.' };
  const caps = entry.capabilities || {};
  const signIn = entry.signIn || {};
  if (caps[kind] === true) return { live: true, coming: false, reason: '' };
  if (kind === 'remove') return { live: false, coming: true, reason: `Removing ${providerLabel(provider)} accounts from the dashboard is not on this server yet.` };
  if (kind === 'recheck') return { live: false, coming: true, reason: 'Re-check is not on this server yet; readings follow the refresh interval.' };
  if (signIn.available === false && signIn.unavailableReason) {
    const why = unavailableText(signIn.unavailableReason, provider);
    if (why.text) return { live: false, coming: why.coming, reason: why.text };
  }
  if (kind === 'add') {
    if (caps.multiAccount === false && finite(entry.accountCount) && entry.accountCount > 0) return { live: false, coming: false, reason: `${providerLabel(provider)} reads one account in this version.` };
    if (finite(entry.accountCount) && entry.accountCount >= 16) return { live: false, coming: false, reason: `${providerLabel(provider)} already has the most accounts allowed.` };
  }
  return { live: false, coming: true, reason: 'Not on this server yet.' };
}
/** Whether the server advertises pasted web-session support for this provider (Qwen, OpenCode Zen, Muse). */
function hasWebSessionCap(entry) {
  return !!entry && typeof entry.capabilities?.webSession === 'boolean';
}
function webSessionGate(entry, provider) {
  if (!hasWebSessionCap(entry)) return null;
  if (entry.capabilities.webSession === true) return { live: true, coming: false, reason: '' };
  const why = unavailableText(entry.capabilities.webSessionReason, provider);
  return { live: false, coming: why.coming, reason: why.text || 'Paste a session over a trusted connection.' };
}
/** A control drawn from a gate: live (enabled), coming (dimmed with the caption) or off with its reason. */
function gated(fields, g, liveTip = '') {
  if (g.live) return action({ ...fields, enabled: true, tip: liveTip });
  return action({ ...fields, enabled: false, coming: g.coming, tip: g.reason });
}
/** One OpenCode Go account's wallet: paste or delete its console session from its own row. */
function openCodeWalletActions(provider, account, entry) {
  if (provider !== 'opencode-go') return [];
  const ws = webSessionGate(entry, provider);
  if (!ws) return [];
  const pasted = hasOpenCodeWalletSession(account);
  const fields = { act: 'paste-session', value: account.id, label: pasted ? 'Reconnect wallet' : 'Paste wallet session', icon: 'key', style: pasted ? 'accent-line' : 'ghost', probe: `paste-session:${account.id}` };
  const list = [gated(fields, ws, 'Paste an opencode.ai/console Cookie header once on a trusted connection for Zen prepaid wallet balance; never shown again.')];
  // Not a trash icon: the row's one trash is the key's own Remove, which stays last (the narrow card puts it beside the
  // name), and this compact button sits in the action area beside Reconnect wallet (device pass r45).
  if (pasted) list.push(action({ act: 'remove-wallet', value: account.id, label: 'Remove wallet', icon: 'close', style: 'ghost', probe: `remove-wallet:${account.id}`, enabled: true, tip: 'Remove this account’s pasted console session. The API key is not changed.' }));
  return list;
}

/** Where the account was read and how fresh it is ("sampled 1m ago"); the status word appears only for an exception. */
function rowStatus(account, now, reg) {
  if (reg?.lifecycle?.state === 'pending_sign_in' || account?.lifecycle?.state === 'pending_sign_in') {
    return { status: 'Needs sign-in', sampled: 'waiting for the first reading', sampledTip: 'Sign in inside the app; the row fills in after its first reading' };
  }
  if (['signing_in', 'verifying'].includes(reg?.lifecycle?.state || account?.lifecycle?.state)) {
    return { status: 'Signing in', sampled: 'sign-in running', sampledTip: 'A sign-in for this account is running' };
  }
  const at = validDate(account.sampledAt) ? account.sampledAt : validDate(account.fetchedAt) ? account.fetchedAt : null;
  const normal = account.status === 'ok' || account.status === 'cached';
  const stale = !!at && now - Date.parse(at) > STALE_MS;
  const signIn = account.provider === 'claude' ? claudeSignInNeeded(account) : '';
  const expiredWithCache = account.status === 'needs_sign_in' && text(account?.source).startsWith('Pasted ') && validDate(account.sampledAt) && Array.isArray(account.windows) && account.windows.length > 0;
  return {
    status: signIn ? `Sign-in needed on ${signIn}` : expiredWithCache ? 'Needs sign-in · cached' : !normal ? statusWord(account) : stale ? 'Stale' : '',
    sampled: at ? `sampled ${relative(at, now)}` : 'no reading yet',
    sampledTip: at ? `Last reading ${dateTime.format(new Date(at))}${account.status === 'cached' || expiredWithCache ? ', from the cache' : ''}` : 'No reading has arrived yet',
  };
}
function sourceLines(provider, account, reg) {
  const def = ACCOUNT_KINDS[provider];
  if (provider === 'claude') {
    const platforms = Array.isArray(account.capabilities?.claudePlatforms) ? account.capabilities.claudePlatforms : [];
    return [def.src, platforms.length ? platforms.map(platformLabel).join(' and ') : hostLabel(account)];
  }
  const pastedSource = text(account?.source).startsWith('Pasted ');
  if (provider === 'qwen') return pastedSource ? ['Pasted console session', hostLabel(account)] : [def.src, 'by browser extension'];
  if (provider === 'muse' && pastedSource) return ['Pasted portal session', hostLabel(account)];
  const credential = reg?.credential;
  if (credential?.kind === 'aac-key') {
    return [credential.last4 ? `API key ending ${credential.last4}` : 'API key', `stored on ${platformLabel(credential.storedOn || (account.host ?? account.platform))}`];
  }
  if (credential?.kind === 'stored-key') {
    return ['Key stored on this computer', hostLabel(account)];
  }
  if (def.kind === 'apikey' && credential?.kind && credential.kind !== 'aac-key') {
    // The OpenCode Go discover entry stands for the stored keys no account names (N2); it is not an app sign-in.
    if (provider === 'opencode-go' && credential.kind === 'discover') return ['Stored keys no account names', hostLabel(account)];
    return ['Signed in through the app', hostLabel(account)];
  }
  return [def.src, hostLabel(account)];
}

/**
 * A Claude profile that is a computer's default desktop profile: marked `isDefault`, or its app-data folder is
 * named "Claude" (any case: both hosts' file systems ignore it). The server applies the same rule.
 */
export function claudeDefaultProfile(profile) {
  if (!profile || typeof profile !== 'object') return false;
  const base = path => text(path).replace(/[\\/]+$/, '').split(/[\\/]/).pop().toLowerCase();
  return [profile.mac, profile.windows].some(launcher => launcher && (launcher.isDefault === true || base(launcher.profilePath) === 'claude'));
}

/**
 * The discover entry a per-key row comes from (card OCG1): the server reads each stored OpenCode Go key no other entry
 * names as its own row, id `<discover entry id>:<8 hex digits of the key's identity digest>`. Null for any other row.
 */
function storedKeyEntry(account, ctx) {
  const match = /^(.+):([0-9a-f]{8})$/.exec(text(account?.id));
  const parent = match ? ctx.registry?.get(match[1]) : null;
  return parent?.credential?.kind === 'discover' && parent.provider === account.provider ? parent : null;
}

/** The remove control for a row: live, refused (reason under the row on click), or coming. */
function removeControl(provider, account, reg, entry, extra = {}) {
  const fields = { kind: 'icon', act: 'remove', value: account.id, icon: 'trash', label: 'Remove', style: 'ghost', probe: `remove:${account.id}` };
  // a refused control is clickable: it opens the reason under the row (act "refuse", value "<row id>\n<code>")
  const refuse = code => action({ ...fields, act: 'refuse', value: `${account.id}\n${code}`, enabled: true, refused: true, tip: REFUSAL_TIP[code] || 'It cannot be removed now.' });
  if (extra.protectedProfile) return refuse('account_protected');
  const g = gate(entry, 'remove', provider);
  if (!g.live) return action({ ...fields, enabled: false, coming: g.coming, tip: g.reason });
  if (!reg) return action({ ...fields, enabled: false, tip: 'Checking whether it can be removed' });
  if (reg.removeRefusal === 'unavailable') return action({ ...fields, enabled: false, tip: 'Could not check whether this account can be removed. Try again after the next refresh.' });
  if (reg.actions?.remove !== true) {
    return coming(fields, `Removing this ${providerLabel(provider)} account from the dashboard is not on this server yet.`);
  }
  if (reg.removeRefusal) return refuse(reg.removeRefusal);
  // Removing the OpenCode Go discover entry deletes no key: it stops reading every stored key no account names (N2).
  if (provider === 'opencode-go' && reg.credential?.kind === 'discover')
    return action({ ...fields, enabled: true, tip: 'Remove stops reading every stored key no account names. No stored key is deleted.' });
  if (provider === 'opencode-go' && reg.credential?.kind === 'stored-key')
    return action({ ...fields, enabled: true, tip: 'Remove hides this discovered key in AI Account Center. The other app keeps its key.' });
  return action({ ...fields, enabled: true, tip: REMOVE_TIP[ACCOUNT_KINDS[provider].kind] || 'Remove' });
}
const REMOVE_TIP = {
  desktop: "Remove moves this profile's Claude data to a 30-day trash on Mac and Windows.",
  device: 'Remove deletes this saved Codex login.',
  cli: 'Remove deletes this saved Antigravity login on Ubuntu.',
  apikey: 'Remove deletes the stored key from the dashboard computer.',
  browser: 'Remove stops reading this account; the browser extension keeps its session.',
  app: 'Remove stops reading this account; the app keeps its session.',
};
const REFUSAL_TIP = {
  account_active: 'This is the live login on its computer, so it cannot be removed.',
  account_default: 'This is the default account. Make another account the default first.',
  account_protected: "This is this computer's default Claude profile. It can't be removed here.",
  last_account: 'This is the last account of this provider.',
  activation_running: 'Another change to these saved logins is running.',
  signin_running: 'A sign-in for this account is running.',
};

/**
 * Central Logins step 3 on: the account signs in through T3 on this computer, so AAC's own Codex device-code sign-in
 * is not offered — it would only save a copy nothing reads or renews. Remove stays where it was. The Leptos Accounts
 * page applies the same rule (web-dashboard/leptos/src/accounts/provider.rs, `shown_actions`).
 */
function t3SignInNote(provider, ctx) {
  if (provider !== 'codex' || ctx.data?.loginsStep3 !== true) return null;
  return action({ kind: 'quiet', label: 'Signs in through T3 on this computer' });
}

function rowActions(provider, account, homeRow, ctx) {
  const def = ACCOUNT_KINDS[provider];
  const entry = providerEntry(ctx.data, provider);
  const reg = ctx.registry.get(account.id) || null;
  switch (def.kind) {
    case 'desktop': {
      const profile = homeRow?.profile || text(account.capabilities?.claudeProfileId);
      const meta = (ctx.profiles || []).find(row => row?.id === profile) || null;
      const needs = Array.isArray(account.signInNeeded) ? account.signInNeeded : [];
      const open = (target, label, platform) => {
        const can = target === 'mac' ? !!homeRow?.canMac : !!homeRow?.canWindows;
        // Claude Desktop needs a sign-in on this computer: Open stays allowed (it shows its sign-in window) and says so first.
        const signIn = can && needs.includes(target);
        return action({ act: 'launch', value: `${profile}:${target}`, label, platform, enabled: LIVE.openClaude && can && !!profile, probe: `open-${target}:${account.id}`,
          ...(signIn ? { style: 'accent-line' } : {}),
          tip: !can ? `Open on ${label} is not set up for this profile`
            : signIn ? `Claude Desktop needs a sign-in on ${label}. Open shows the Claude Desktop sign-in window for ${text(account.email) || 'this profile'}; sign in once on that computer. Claude Code sign-ins are checked separately.`
              : `Open ${text(account.email) || 'this profile'} in its own Claude profile on ${label}, to use it or sign in again` });
      };
      const protectedProfile = claudeDefaultProfile(meta) || reg?.removeRefusal === 'account_protected' || reg?.removeRefusal === 'account_default';
      return [open('mac', 'Mac', 'apple'), open('windows', 'Windows', 'windows'), removeControl(provider, account, reg, entry, { protectedProfile })];
    }
    case 'device': {
      const g = gate(entry, 'signInAgain', provider);
      const fields = { act: 'signin-again', value: account.id, label: 'Sign in again', icon: 'login', probe: `signin-again:${account.id}` };
      // The live login signs in again like any other: the server renews ~/.codex in place.
      const again = !g.live ? gated(fields, g)
        : reg && reg.actions?.signInAgain === false ? action({ ...fields, enabled: false, tip: 'A sign-in is not possible for this account now.' })
          : action({ ...fields, enabled: true, tip: account.isActive === true
            ? 'Run the device-code login for this profile again; the live login on Ubuntu is renewed too, and its history stays.'
            : 'Run the device-code login for this profile again; its history stays.' });
      return [t3SignInNote(provider, ctx) || again, removeControl(provider, account, reg, entry)];
    }
    case 'cli': {
      const signinFields = { act: 'signin-again', value: account.id, label: 'Sign in again', icon: 'login', probe: `signin-again:${account.id}` };
      // The live login signs in again like any other: the server renews the live Antigravity
      // login on Ubuntu in place. The registry's refusal names it, and so does the inventory's selected profile bound
      // to this row, which arrives with the dashboard before the registry catches up (deep review 2026-11-26: a newly
      // live login briefly promised a terminal command). The registry still gates the action itself.
      const isLive = reg?.removeRefusal === 'account_active'
        || antigravityView(ctx.data, ctx.antigravityInventory).antigravityAccounts.some(row => row.id === account.id && row.selected);
      const signin = !reg ? action({ ...signinFields, enabled: false, tip: 'Checking what this account can do' })
        : reg.actions?.signInAgain !== true ? action({ ...signinFields, enabled: false, tip: 'Signing in is not possible for this account now.' })
          : action({ ...signinFields, enabled: true, tip: isLive
            ? 'Sign in again on Ubuntu; the live Antigravity login there is renewed too, and its history stays.'
            : 'Sign in from a terminal on Ubuntu; the dashboard shows the command in a panel below.' });
      return [signin, removeControl(provider, account, reg, entry)];
    }
    case 'apikey': {
      const wallet = openCodeWalletActions(provider, account, entry);
      // A key stored on the reading computer outside the dashboard (card OCG1): Re-check reads that one key; it has
      // no key of the dashboard's to replace. Removing a discover entry stops reading every stored key no account
      // names, so that clause appears only when the entry covers more than this one key (N1). An explicit
      // stored-key descriptor names this row's key and does not carry that discover-entry warning.
      const keyEntry = reg ? null : storedKeyEntry(account, ctx);
      const storedKey = reg?.credential?.kind === 'stored-key' ? reg : keyEntry;
      if (storedKey) {
        const host = hostLabel(account);
        const unnamed = keyEntry
          ? (Array.isArray(ctx.data?.accounts) ? ctx.data.accounts : [])
            .filter(other => storedKeyEntry(other, ctx) === keyEntry).length
          : 1;
        const serverRow = reg?.credential?.kind === 'stored-key';
        if (!serverRow) {
          const check = { act: 'recheck', value: account.id, label: 'Re-check', icon: 'refresh', probe: `recheck:${account.id}` };
          const live = LIVE.recheck && storedKey.actions?.recheck !== false;
          const recheck = live ? action({ ...check, enabled: true, tip: 'Read this stored key again now.' })
            : action({ ...check, enabled: false, tip: 'Re-check is not available for this account.' });
          return [recheck, ...wallet, action({ kind: 'icon', act: 'remove', value: account.id, icon: 'trash', label: 'Remove', style: 'ghost', probe: `remove:${account.id}`, enabled: false,
            tip: `Stored on ${host} outside the dashboard (OMP, OpenCode or the environment). Remove it there to stop reading it.${unnamed > 1 ? ' Removing it here would stop reading every stored key no account names.' : ''}` })];
        }
        const g = gate(entry, 'replaceKey', provider);
        const fields = { act: 'replace-key', value: account.id, label: 'Replace key', icon: 'key', style: 'accent-line', probe: `replace-key:${account.id}` };
        const replace = !g.live ? gated(fields, g)
          : storedKey.actions?.replaceKey !== true ? action({ ...fields, enabled: false, tip: 'Replacing this key is not possible now.' })
            : action({ ...fields, enabled: true, tip: 'Store a new key in AI Account Center for this account; it is checked first, and the key in the other app is never changed.' });
        return [replace, ...wallet, removeControl(provider, account, reg, entry)];
      }
      // A key the provider's own app or config holds (never AAC-stored): no key action at all, only Re-check.
      if (reg?.credential?.kind && reg.credential.kind !== 'aac-key') {
        const check = { act: 'recheck', value: account.id, label: 'Re-check', icon: 'refresh', probe: `recheck:${account.id}` };
        const live = LIVE.recheck && reg.actions?.recheck !== false;
        return [live ? action({ ...check, enabled: true, tip: 'Read the session again now.' })
          : action({ ...check, enabled: false, tip: 'Re-check is not available for this account.' }),
        ...wallet, removeControl(provider, account, reg, entry)];
      }
      const g = gate(entry, 'replaceKey', provider);
      const fields = { act: 'replace-key', value: account.id, label: 'Replace key', icon: 'key', style: 'accent-line', probe: `replace-key:${account.id}` };
      let replace;
      if (!g.live) replace = gated(fields, g);
      else if (!reg) replace = action({ ...fields, enabled: false, tip: 'Checking what this account can do' });
      else if (reg.actions?.replaceKey !== true) replace = action({ ...fields, enabled: false, tip: 'Replacing this key is not possible now.' });
      else replace = action({ ...fields, enabled: true, tip: 'Store a new key; it is checked first and the old one stays if it is refused.' });
      return [replace, ...wallet, removeControl(provider, account, reg, entry)];
    }
    case 'browser': {
      const ws = webSessionGate(entry, provider);
      if (ws) {
        const reconnect = account.status === 'needs_sign_in';
        const fields = { act: 'paste-session', value: provider, label: reconnect ? 'Reconnect session' : 'Paste session', icon: 'key', style: reconnect ? 'accent-line' : 'default', probe: `paste-session:${provider}` };
        return [gated(fields, ws, 'Paste a fresh Qwen console Cookie header; stored privately and never shown again.'),
          removeControl(provider, account, reg, entry)];
      }
      const fields = { act: 'signin', value: account.id, label: 'Sign in again', icon: 'login', probe: `signin:${account.id}` };
      const g = gate(entry, 'signInAgain', provider);
      const signin = g.live && (!reg || reg.actions?.signInAgain !== false)
        ? action({ ...fields, enabled: !!reg, tip: 'Open the console in the browser with the extension and sign in there; then re-check.' })
        : gated(fields, g.live ? { live: false, coming: false, reason: 'Signing in is not possible for this account now.' } : g);
      return [signin, removeControl(provider, account, reg, entry)];
    }
    case 'app': {
      if (provider === 'muse') {
        const ws = webSessionGate(entry, provider);
        if (ws) {
          const reconnect = account.status === 'needs_sign_in';
          const fields = { act: 'paste-session', value: provider, label: reconnect ? 'Reconnect session' : 'Paste session', icon: 'key', style: reconnect ? 'accent-line' : 'default', probe: `paste-session:${provider}` };
          return [gated(fields, ws, 'Paste a dev.meta.ai portal Cookie header; stored privately and never shown again.'),
            removeControl(provider, account, reg, entry)];
        }
      }
      return [action({ kind: 'quiet', label: 'Session from the app' }), removeControl(provider, account, reg, entry)];
    }
    default:
      return [];
  }
}

function footActions(provider, accounts, ctx) {
  const def = ACCOUNT_KINDS[provider];
  const entry = providerEntry(ctx.data, provider);
  const label = providerLabel(provider);
  const flowOpen = !!ctx.flows?.[provider];
  const add = gate(entry, 'add', provider);
  switch (def.kind) {
    case 'desktop': case 'device': case 'cli':
      return [gated({ act: 'add', value: provider, label: 'Add account', icon: 'plus', style: 'primary', probe: `add:${provider}`, enabled: !flowOpen }, add,
        provider === 'claude' ? 'Create a new Claude desktop profile on Mac and Windows, then sign in inside the app.'
          : provider === 'codex' ? 'Start a device-code sign-in for a new Codex profile; you approve a short code in any browser.'
            : 'Run the Antigravity CLI login on Ubuntu under supervision.')];
    case 'app': case 'browser': {
      const first = accounts[0] || null;
      const reg = first ? ctx.registry.get(first.id) : null;
      const ws = (provider === 'qwen' || provider === 'muse') ? webSessionGate(entry, provider) : null;
      const signInGate = first ? gate(entry, 'signInAgain', provider) : add;
      const signin = ws
        ? gated({ act: 'paste-session', value: provider, label: first?.status === 'needs_sign_in' ? 'Reconnect session' : 'Paste session', icon: 'key', style: 'primary', probe: `paste-session:${provider}` }, ws,
          provider === 'qwen'
            ? 'Paste a Qwen console Cookie header once on a trusted connection; never shown again.'
            : 'Paste a dev.meta.ai Cookie header once on a trusted connection for Muse Code portal quota; never shown again.')
        : gated({ act: 'session-signin', value: provider, label: 'Sign in', icon: def.kind === 'browser' ? 'globe' : 'login', probe: `session-signin:${provider}` }, signInGate,
          provider === 'muse' ? 'Start a device-code sign-in on the Mac; approve a code in any browser, then Sync in the Brave extension.'
            : provider === 'cursor' ? 'Sign in inside Cursor on any computer the dashboard reads, then re-check. The dashboard uses whichever of those computers is signed in.'
              : def.kind === 'browser' ? 'Open the console in the browser with the extension and sign in there; then re-check.' : `Open ${label} on its computer and sign in there; then re-check.`);
      const recheckGate = first ? (reg ? (reg.actions?.recheck === true ? { live: true } : { live: false, coming: false, reason: 'Re-check is not available for this account.' }) : gate(entry, 'recheck', provider))
        : { live: false, coming: false, reason: `Sign in first; there is no ${label} account to check yet.` };
      const recheck = gated({ act: 'recheck', value: first?.id || provider, label: 'Re-check', icon: 'refresh', probe: `recheck:${provider}`, busy: ctx.busyAct === `recheck:${first?.id}` }, recheckGate, 'Read the session again now.');
      return [signin, recheck];
    }
    case 'apikey': {
      const fields = accounts.length
        ? { act: 'add-key', value: provider, label: `Add another ${label} key`, icon: 'plus', style: 'ghost', probe: `add-key:${provider}` }
        : { act: 'add-key', value: provider, label: `Add ${article(label)} ${label} key`, icon: 'key', style: 'primary', probe: `add-key:${provider}` };
      return [gated(fields, add, 'Each key becomes its own account; the key is stored on the dashboard computer and never shown again.')];
    }
    default:
      return [];
  }
}

// ---------------------------------------------------------------- the inline flows (add, sign in again, keys, guides)
const STEPS = {
  'job-add': ['Name the profile', 'Approve the code', 'Signed in'],
  'job-again': ['Approve the code', 'Signed in'],
  'claude-add': ['Name the profile', 'Account email', 'Where to sign in', 'Sign in'],
  'key-add': ['Paste the key', 'Check', 'Stored'],
  'key-replace': ['Paste the key', 'Check', 'Stored'],
  'web-session': ['Paste cookie', 'Verify', 'Saved'],
  guide: ['Open', 'Sign in', 'Re-check'],
  terminal: ['Run the command'],
  purge: ['Type DELETE', 'Deleted'],
  'remove-email': ['Type the email', 'Removed'],
};
const btn = (act, value, label, fields = {}) => action({ act, value, label, enabled: true, probe: `${act}:${value}`, ...fields });
const expiresLine = (iso, now) => validDate(iso) ? `Code expires at ${clockFmt.format(new Date(iso))}${Date.parse(iso) - now < 120_000 ? ' (soon)' : ''}` : '';

/**
 * The flow panel under a provider section. `f` is bridge.js's flow state:
 * { type, step, provider, accountId?, email?, name?, job?, error?: {title, body}, result?, guide?, fallback?, command?, busy? }
 */
export function flowView(provider, f, ctx = {}) {
  const now = ctx.now ?? Date.now();
  const closed = { open: false, key: '', title: '', body: '', steps: [], cur: 0, inputKind: '', inputLabel: '', inputPlaceholder: '', inputSeed: '', inputPassword: false, labelField: false,
    codeShown: false, codeUrl: '', codeText: '', codeExpires: '', codeInput: false, waiting: '', done: '', error: '', errorBody: '', note: '', actions: [] };
  if (!f) return closed;
  const label = providerLabel(provider);
  const v = { ...closed, open: true, key: `${f.type}:${f.accountId || ''}:${f.serial || 0}` };
  const cancel = btn('flow-cancel', provider, 'Cancel', { style: 'ghost' });
  const close = btn('flow-cancel', provider, 'Close', { style: 'ghost' });
  const doneBtn = btn('flow-done', provider, 'Done', { style: 'default' });
  const err = () => { if (f.error) { v.error = text(f.error.title); v.errorBody = text(f.error.body); } };
  const trustNote = ctx.trustNote || '';
  switch (f.type) {
    case 'job-add': case 'job-again': {
      v.steps = STEPS[f.type];
      const again = f.type === 'job-again';
      const job = f.job || null;
      const who = again ? text(f.email) || 'this account' : text(f.name) || 'the new profile';
      if (f.step === 'name') {
        v.cur = 0;
        v.title = `Add ${article(label)} ${label} account`;
        v.body = "Name the profile. It keeps this account's sign-in apart from the others.";
        Object.assign(v, { inputKind: 'name', inputLabel: 'Profile name', inputPlaceholder: 'codex-2', inputSeed: text(f.name) });
        v.actions = [btn('flow-submit', provider, 'Continue', { style: 'primary', busy: !!f.busy, enabled: !f.busy }), cancel];
        err();
        return v;
      }
      if (f.step === 'starting' || !job || job.state === 'starting') {
        v.cur = again ? 0 : 1;
        v.title = again ? `Sign in again as ${who}` : `Signing in ${who}`;
        v.waiting = `Starting the ${label} sign-in on ${provider === 'muse' ? 'the Mac' : 'Ubuntu'}`;
        v.actions = [cancel];
        return v;
      }
      const state = job.state;
      if (state === 'succeeded') {
        v.cur = v.steps.length;
        const email = text(job.result?.email);
        v.done = again ? 'Signed in again' : `${text(job.profileName) || who} is signed in${email ? ` as ${email}` : ''}`;
        v.body = again ? `${who} refreshes on the next cycle.` : `It joins the ${label} list as an inactive account; its first reading arrives with the next refresh.`;
        v.actions = [doneBtn];
        return v;
      }
      if (['failed', 'expired', 'cancelled'].includes(state)) {
        v.cur = again ? 0 : 1;
        v.title = state === 'cancelled' ? 'Sign-in cancelled' : 'The sign-in did not finish';
        v.error = state === 'cancelled' ? 'Nothing was saved.' : jobErrorText(job);
        v.actions = [btn('flow-retry', provider, 'Start again', { style: 'primary' }), close];
        return v;
      }
      v.cur = again ? 0 : 1;
      if (state === 'verifying') {
        v.title = again ? `Sign in again as ${who}` : `Signing in ${who}`;
        v.waiting = 'Approved. Saving the sign-in on the dashboard computer';
        v.actions = [cancel];
        return v;
      }
      const ver = job.verification;
      v.title = job.kind === 'supervised-cli' ? 'Sign in with Google in a browser' : 'Approve the sign-in in any browser';
      if (ver && text(ver.url)) {
        v.codeShown = true;
        v.codeUrl = text(ver.url);
        v.codeText = text(ver.userCode);
        v.codeExpires = expiresLine(ver.expiresAt, now);
        v.body = job.kind === 'supervised-cli'
          ? 'Open the sign-in page the CLI prepared, choose the account, then paste the code Google shows.'
          : again ? 'Open the verification page and enter the code. The profile and its history stay as they are.'
            : `Open the verification page, sign in to the account you want as ${who}, and enter this code.`;
      } else {
        v.body = 'The page and code are only shown on a trusted connection. Open this page on the dashboard computer, or turn on local network trust there.';
      }
      if (state === 'awaiting_code') {
        Object.assign(v, { codeInput: true, inputKind: 'code', inputLabel: 'Code from the sign-in page', inputPlaceholder: 'Paste the code', inputSeed: '' });
        v.actions = [btn('flow-submit', provider, 'Submit code', { style: 'primary', busy: !!f.busy, enabled: !f.busy }),
          ...(v.codeUrl ? [btn('flow-open-url', provider, 'Open sign-in page', { icon: 'external' })] : []), cancel];
      } else {
        v.waiting = `Waiting for approval${job.kind === 'device-code' ? '' : ' in the browser'}`;
        v.actions = [...(v.codeUrl ? [btn('flow-open-url', provider, 'Open verification page', { icon: 'external', style: 'primary' })] : []),
          ...(v.codeText ? [btn('flow-copy', provider, 'Copy code', { icon: 'copy' })] : []), cancel];
      }
      v.note = trustNote;
      err();
      return v;
    }
    case 'claude-add': {
      v.steps = STEPS[f.type];
      if (f.step === 'name') {
        v.title = 'Add a Claude account';
        v.body = 'Each Claude account gets its own desktop profile on Mac and Windows, so several stay signed in side by side.';
        Object.assign(v, { inputKind: 'name', inputLabel: 'Profile name', inputPlaceholder: 'work-2', inputSeed: text(f.name) });
        v.actions = [btn('flow-submit', provider, 'Continue', { style: 'primary', busy: !!f.busy, enabled: !f.busy }), cancel];
        err();
        return v;
      }
      if (f.step === 'email') {
        v.cur = 1;
        v.title = 'Which account will sign in?';
        v.body = 'Re-check pins this email when the sign-in lands; the first reading verifies it against the provider.';
        Object.assign(v, { inputKind: 'email', inputLabel: 'Account email', inputPlaceholder: 'name@example.com', inputSeed: text(f.accountEmail) });
        v.actions = [btn('flow-submit', provider, 'Continue', { style: 'primary', busy: !!f.busy, enabled: !f.busy }), cancel];
        err();
        return v;
      }
      if (f.step === 'host') {
        v.cur = 2;
        v.title = 'Where will you sign in?';
        v.body = 'Claude opens there right after the profile is created.';
        v.actions = [
          btn('claude-host', `${provider}:mac`, 'Sign in on Mac', { style: 'primary', platform: 'apple', busy: !!f.busy, enabled: !f.busy }),
          btn('claude-host', `${provider}:windows`, 'Sign in on Windows', { platform: 'windows', busy: !!f.busy, enabled: !f.busy }),
          cancel,
        ];
        err();
        return v;
      }
      if (f.step === 'creating') {
        v.cur = 2;
        v.title = `Creating ${text(f.name)}`;
        v.waiting = 'Creating the profile and its launchers on Mac and Windows';
        return v;
      }
      v.cur = 3;
      const hostLabel = f.host === 'windows' ? 'Windows' : 'the Mac';
      v.done = `Profile ${text(f.name)} created`;
      if (f.checked && f.found) {
        v.body = `Signed in as ${text(f.accountEmail) || 'the account'}. Its row is live.`;
      } else if (f.opened === false) {
        v.body = `The profile is created, but Claude could not be opened on ${hostLabel}. Open it below and sign in there.`;
      } else {
        v.body = 'Sign in in the Claude window that just opened.';
      }
      v.actions = [
        ...(f.opened === false ? [btn('claude-open', provider, `Open on ${f.host === 'windows' ? 'Windows' : 'Mac'} again`, { style: 'primary', busy: !!f.busy, enabled: !f.busy })] : []),
        ...(!(f.checked && f.found) ? [btn('flow-recheck', provider, 'Re-check', { busy: ctx.busyAct === `recheck:${f.accountId}`, enabled: !f.busy && !!f.accountId })] : []),
        doneBtn,
      ];
      err();
      return v;
    }
    case 'key-add': case 'key-replace': {
      v.steps = STEPS[f.type];
      const replace = f.type === 'key-replace';
      if (f.step === 'key') {
        v.title = replace ? `Replace the ${label} API key` : f.second ? `Add another ${label} key` : `Add ${article(label)} ${label} API key`;
        v.body = 'The key is stored on the dashboard computer and never shown again, here or anywhere else.';
        Object.assign(v, { inputKind: 'key', inputLabel: 'API key', inputPlaceholder: 'Paste the key', inputPassword: true, labelField: !replace });
        v.actions = [btn('flow-submit', provider, replace ? 'Replace key' : 'Save key', { style: 'primary', busy: !!f.busy, enabled: !f.busy }), cancel];
        v.note = trustNote;
        err();
        return v;
      }
      if (f.step === 'checking') {
        v.cur = 1;
        v.title = 'Checking the key';
        v.waiting = `Asking ${label} for usage with the new key`;
        return v;
      }
      v.cur = 3;
      const last4 = text(f.result?.account?.credential?.last4);
      v.done = `${replace ? 'Key replaced' : 'Key stored'}${last4 ? `, ending in ${last4}` : ''}`;
      v.body = f.result?.check === 'unverified'
        ? `${label} could not be reached to check it, so it was kept; the row shows its readings after the next refresh.`
        : 'Only the dashboard computer keeps it; this page no longer has it.';
      v.actions = [doneBtn];
      return v;
    }
    case 'web-session': {
      v.steps = STEPS['web-session'];
      const surface = f.surface || (provider === 'opencode-go' ? 'opencode-wallet' : provider);
      if (f.step === 'paste') {
        const region = f.region === 'cn' ? 'cn' : 'intl';
        if (surface === 'qwen') {
          v.title = 'Paste Qwen console session';
          v.body = region === 'cn'
            ? 'In your browser, sign in at bailian.console.aliyun.com, open DevTools Network, copy the Cookie request header, and paste it below. Stored privately and never shown again.'
            : 'In your browser, sign in at home.qwencloud.com, open DevTools Network, copy the Cookie request header, and paste it below. Stored privately and never shown again.';
          Object.assign(v, { inputKind: 'web-session', inputLabel: 'Cookie header', inputPlaceholder: 'Paste Cookie header', inputPassword: true });
          v.actions = [
            btn('flow-submit', provider, 'Verify and save', { style: 'primary', busy: !!f.busy, enabled: !f.busy }),
            btn('web-session-region', 'qwen:intl', 'International', { style: region === 'intl' ? 'accent-line' : 'ghost', enabled: !f.busy }),
            btn('web-session-region', 'qwen:cn', 'China', { style: region === 'cn' ? 'accent-line' : 'ghost', enabled: !f.busy }),
            cancel,
          ];
        } else if (surface === 'opencode-wallet') {
          const account = f.accountId ? (ctx.data?.accounts || []).find(a => a?.id === f.accountId) : null;
          const who = text(account?.label) || text(account?.email);
          v.title = who ? `Paste wallet session for ${who}` : 'Paste OpenCode console wallet session';
          v.body = 'In your browser, sign in at opencode.ai/console, open DevTools Network, copy the Cookie header (containing auth or __Host-console_session), and paste it below. Stored privately and never shown again.';
          Object.assign(v, { inputKind: 'web-session', inputLabel: 'Cookie header', inputPlaceholder: 'auth=...; __Host-console_session=...', inputPassword: true });
          v.actions = [btn('flow-submit', provider, 'Verify and save', { style: 'primary', busy: !!f.busy, enabled: !f.busy }), cancel];
        } else {
          v.title = 'Paste Muse Code portal session';
          v.body = 'In your browser, sign in at dev.meta.ai, open DevTools Network, copy the Cookie header (containing llama_dev_sess or llm_sess — never a dca: CLI token), and paste it below. Stored privately and never shown again.';
          Object.assign(v, { inputKind: 'web-session', inputLabel: 'Cookie header', inputPlaceholder: 'llama_dev_sess=...', inputPassword: true });
          v.actions = [btn('flow-submit', provider, 'Verify and save', { style: 'primary', busy: !!f.busy, enabled: !f.busy }), cancel];
        }
        v.note = trustNote;
        err();
        return v;
      }
      if (f.step === 'checking') {
        v.cur = 1;
        v.title = 'Verifying session';
        v.waiting = `Checking the pasted ${label} session directly over HTTPS`;
        return v;
      }
      if (f.step === 'choose') {
        v.cur = 1;
        const isTeam = f.choiceKind === 'team';
        v.title = isTeam ? 'Choose a Muse Code team' : 'Choose an OpenCode workspace';
        v.body = isTeam
          ? 'Multiple Muse Code teams belong to this session. Pick the team you want the dashboard to read.'
          : 'Multiple OpenCode workspaces belong to this session. Pick the workspace with your prepaid Zen wallet.';
        const choices = Array.isArray(f.choices) ? f.choices : [];
        v.actions = [
          ...choices.map((c, idx) => btn('web-session-pick', `${provider}:${text(c.id)}`, text(c.name) || text(c.id), { style: idx === 0 ? 'primary' : 'default', busy: !!f.busy, enabled: !f.busy })),
          cancel,
        ];
        err();
        return v;
      }
      v.cur = 3;
      const meta = f.result?.session || {};
      const detail = text(meta.email) || text(meta.workspaceId) || (text(meta.teamId) ? `team ${meta.teamId}` : '') || (meta.region === 'cn' ? 'China console' : meta.region === 'intl' ? 'International console' : '');
      v.done = `${label} session saved${detail ? ` (${detail})` : ''}`;
      v.body = 'Only the dashboard computer keeps it; this page no longer has it. Readings continue on the refresh interval.';
      v.actions = [doneBtn];
      return v;
    }
    case 'guide': {
      v.steps = STEPS.guide;
      const g = f.guide || {};
      v.title = `Sign in to ${label}`;
      if (g.kind === 'open-app') {
        const where = (Array.isArray(g.platforms) ? g.platforms : []).map(platformLabel).join(' or ') || 'its computer';
        v.body = provider === 'cursor'
          ? 'Sign in inside Cursor on any computer the dashboard reads, then re-check. The dashboard uses whichever of those computers is signed in.'
          : `Open ${label} on ${where} and sign in there, then re-check. The dashboard reads that session.`;
        v.actions = [...(Array.isArray(g.platforms) ? g.platforms : []).filter(p => ['mac', 'windows'].includes(p)).map(p =>
          btn('flow-open-app', `${provider}:${p}`, `Open on ${platformLabel(p)}`, { platform: p === 'mac' ? 'apple' : 'windows', busy: ctx.busyAct === `open:${provider}:${p}` }))];
      } else {
        const where = platformLabel(g.platform || (provider === 'qwen' ? 'windows' : 'mac'));
        v.body = provider === 'qwen'
          ? `On ${where}, open the Qwen console in the browser that has the AI Account Center extension and sign in there. The extension syncs the session; then re-check.`
          : `On ${where}, open the console in the browser that has the AI Account Center extension and sign in there. The extension syncs the session; then re-check.`;
      }
      v.cur = f.checked ? 2 : 1;
      v.actions.push(btn('flow-recheck', provider, 'Re-check', { icon: 'refresh', style: 'primary', busy: !!f.busy, enabled: !f.busy && !!f.accountId }));
      v.actions.push(close);
      if (f.found) { v.cur = 3; v.done = 'Session found'; v.body = 'Readings continue on the normal refresh interval.'; v.actions = [doneBtn]; }
      err();
      return v;
    }
    case 'remove-email': {
      v.steps = STEPS['remove-email'];
      const who = text(f.name) || 'this account';
      v.title = `Remove ${who}?`;
      const effects = (Array.isArray(f.effects) ? f.effects : []).filter(e => typeof e === 'string').join(' ');
      v.body = `${effects || 'Its Claude data moves to the trash on Mac and Windows for 30 days.'} Type the account email to confirm.`;
      Object.assign(v, { inputKind: 'email', inputLabel: 'Account email', inputPlaceholder: who.includes('@') ? who : 'name@example.com', inputSeed: '' });
      v.actions = [btn('flow-submit', provider, 'Remove', { style: 'danger-solid', busy: !!f.busy, enabled: !f.busy }), cancel];
      err();
      return v;
    }
    case 'terminal': {
      v.steps = STEPS.terminal;
      v.cur = 0;
      const who = text(f.email) || 'this account';
      const command = text(f.command);
      v.title = `Sign in again as ${who}`;
      v.body = command
        ? `Antigravity signs in on Ubuntu, outside the browser. Run this command there: ${command}. The dashboard picks the account up when it is done.`
        : 'The sign-in command is missing. Close this panel and choose Sign in again once more.';
      if (command && !f.terminalExpired) v.waiting = 'Waiting for the terminal sign-in to finish';
      if (command && f.terminalExpired) v.body += ' The 15-minute watch has lapsed; refresh the dashboard if the sign-in finished.';
      v.actions = [
        ...(command ? [btn('flow-copy', provider, 'Copy command', { icon: 'copy' })] : []),
        close,
      ];
      err();
      return v;
    }
    case 'purge': {
      v.steps = STEPS.purge;
      const who = text(f.label) || 'this profile';
      if (f.step === 'asking') {
        v.title = `Delete ${who} now?`;
        v.waiting = 'Checking what deleting it does';
        v.actions = [cancel];
        return v;
      }
      if (f.step === 'done') {
        v.cur = 2;
        v.done = `${who} deleted for good`;
        v.body = 'Its Claude data is gone on Mac and Windows. The trash no longer lists it.';
        v.actions = [doneBtn];
        return v;
      }
      v.title = `Delete ${who} now?`;
      const effects = (Array.isArray(f.effects) ? f.effects : []).filter(e => typeof e === 'string').join(' ');
      v.body = effects || 'Its Claude data is deleted for good on Mac and Windows. This cannot be undone.';
      Object.assign(v, { inputKind: 'purge', inputLabel: 'Type DELETE to confirm', inputPlaceholder: 'DELETE', inputSeed: '' });
      v.actions = [btn('flow-submit', provider, 'Delete now', { style: 'danger-solid', busy: !!f.busy, enabled: !f.busy }), cancel];
      err();
      return v;
    }
    default:
      return closed;
  }
}

// ---------------------------------------------------------------- the line under a row (remove, refusals) and the trash
/**
 * `l` is bridge.js's line state for a row: { kind: 'asking'|'confirm'|'refused'|'removing', token?, effects?, code? }.
 */
export function lineView(rowId, label, l, ctx = {}) {
  const none = { shown: false, kind: '', icon: '', lead: '', text: '', actions: [] };
  if (!l) return none;
  const keep = btn('line-cancel', rowId, 'Keep', { style: 'ghost' });
  if (l.kind === 'rename') {
    return { shown: true, kind: 'refuse', icon: 'alert', lead: text(l.title), text: text(l.body), actions: [btn('line-cancel', rowId, 'OK')] };
  }
  if (l.kind === 'refused') {
    return { shown: true, kind: 'refuse', icon: 'alert', lead: label, text: REFUSAL_LINE[l.code] || 'cannot be removed now.', actions: [btn('line-cancel', rowId, 'OK')] };
  }
  if (l.kind === 'asking' || l.kind === 'removing') {
    return { shown: true, kind: 'busy', icon: 'trash', lead: label, text: l.kind === 'removing' ? (ctx.restore ? 'Restoring…' : 'Removing…') : 'Checking what removing it does…', actions: [] };
  }
  const effects = (Array.isArray(l.effects) ? l.effects : []).filter(e => typeof e === 'string').join(' ');
  const verb = ctx.restore ? 'Restore' : 'Remove';
  return {
    shown: true, kind: 'confirm', icon: ctx.restore ? 'rotate' : 'trash', lead: `${verb} ${label}?`,
    text: effects || (ctx.restore ? 'It moves back from the trash.' : 'It stops being read here.'),
    actions: [keep, btn(ctx.restore ? 'restore-commit' : 'remove-commit', rowId, verb, { style: ctx.restore ? 'accent-line' : 'danger-solid' })],
  };
}
const REFUSAL_LINE = {
  account_active: 'is the live login on its computer, so it cannot be removed.',
  account_default: 'is the saved default. Make another account the default first.',
  account_protected: "is this computer's default Claude profile. It can't be removed here.",
  last_account: 'is the last account of this provider, so it stays.',
  activation_running: 'cannot be removed while another change to these saved logins runs. Try again when it finishes.',
  signin_running: 'cannot be removed while its sign-in runs. Finish or cancel the sign-in first.',
  app_running: 'is open in Claude on one of the computers. Quit it there first.',
  app_state_unknown: 'could not be checked: whether Claude is open is unknown. Try again later.',
};

function trashRows(entries, ctx, now) {
  return (Array.isArray(entries) ? entries : []).filter(e => e && e.provider === 'claude').map(entry => {
    const deleting = entry.state === 'deleting';
    const when = validDate(entry.purgeAfter) ? dayFmt.format(new Date(entry.purgeAfter)) : '';
    const restore = deleting
      ? action({ act: 'restore', value: entry.trashId, label: 'Restore', icon: 'rotate', enabled: false, tip: 'It is being deleted for good.', probe: `restore:${entry.trashId}` })
      : action({ act: 'restore', value: entry.trashId, label: 'Restore', icon: 'rotate', enabled: true, tip: 'Move its Claude data back on Mac and Windows and list it again.', probe: `restore:${entry.trashId}` });
    const purge = deleting
      ? action({ act: 'purge', value: entry.trashId, label: 'Delete now', style: 'ghost', enabled: false, tip: 'It is being deleted for good.', probe: `purge:${entry.trashId}` })
      : action({ act: 'purge', value: entry.trashId, label: 'Delete now', style: 'ghost', enabled: LIVE.purgeNow, coming: !LIVE.purgeNow, tip: LIVE.purgeNow ? 'Delete its Claude data for good on Mac and Windows now. Type DELETE to confirm.' : 'Deleting from the trash before the 30 days is not on this server yet; the trash empties itself.', probe: `purge:${entry.trashId}` });
    return {
      id: entry.trashId, label: text(entry.label) || 'Claude profile',
      sub: deleting ? 'Deleting for good' : `${validDate(entry.trashedAt) ? `moved to the trash ${relative(entry.trashedAt, now)}` : 'in the trash'}${when ? ` · deleted for good ${when}` : ''}`,
      actions: [restore, purge],
      line: lineView(entry.trashId, text(entry.label) || 'this profile', ctx.lines?.[`trash:${entry.trashId}`], { restore: true }),
    };
  });
}

// ---------------------------------------------------------------- Update apps results
// Nas1 is a second Ubuntu computer: it reuses the Ubuntu glyph.
const UPDATE_HOSTS = ['mac', 'windows', ...HOST_IDS.filter(id => id !== 'mac' && id !== 'windows')].map(id => [id, HOST_LABELS[id], hostIcon(id)]);
const UPDATE_APP_NAMES = {
  'antigravity-cli': 'Antigravity CLI', 'muse-code': 'Muse Code', omp: 'OMP', 'codex-cli': 'Codex CLI',
  'codex-desktop': 'Codex Desktop', 'claude-code': 'Claude Code', 'claude-desktop': 'Claude Desktop', zcode: 'ZCode',
  't3-acp-adapters': 'T3 ACP adapters', 't3-code': 'T3 Code',
  'cursor-cli': 'Cursor CLI', 'antigravity-acp': 'Antigravity ACP (T3)',
};
const RESULT = {
  updated: ['Updated', 'good'], current: ['Already current', ''], not_installed: ['Not installed', ''],
  failed: ['Failed', 'crit'], restart_failed: ['Updated, restart failed', 'crit'],
  skipped: ['Skipped: cancelled', ''], action_required: ['Needs action', 'warn'],
  held: ['Update held', 'warn'],
};
// A held Antigravity row names the build it did not install when the helper read it.
const VERSION_WORD = /^\d+(?:\.[0-9A-Za-z-]+){1,5}(?:[+-][0-9A-Za-z.-]+)?$/;
const heldTip = (row) => {
  const held = text(row.heldVersion);
  if (!held || held.length > 64 || !VERSION_WORD.test(held)) return text(row.message);
  const kept = text(row.version);
  return `Update held: Antigravity ${held} is waiting for a review${kept ? `; ${kept} stays installed` : ''}.`;
};
// An Antigravity ACP release a sign-in hold did not install.
const heldOffer = (row) => {
  const held = text(row.heldVersion);
  return row.status !== 'held' && held && held.length <= 64 && VERSION_WORD.test(held) ? `${held} is available` : '';
};
// One adapter part: "muse-acp 0.10.0 to 0.10.1" when it moved, "zcode-acp-server version 0.65.1" when not.
const partWords = (part) => {
  const previous = text(part.previousVersion);
  const version = text(part.version);
  const words = previous && version && previous !== version ? `${previous} to ${version}` : version ? `version ${version}` : '';
  return [text(part.name), words].filter(Boolean).join(' ');
};
// An unknown row on an unreachable host names the computer; any other unknown stays a plain word.
const unknownWord = (row, label) => {
  const message = text(row.message);
  if (message.includes('not reachable')) return `Unknown: ${label} not reachable`;
  if (message.startsWith('Check timed out')) return 'Check timed out';
  if (message.startsWith('Timed out')) return 'Timed out';
  return 'Unknown';
};
// A row that needs the user says what to do in its own words, never "failed".
const actionWord = (row) => {
  const message = text(row.message);
  if (message.startsWith('Quit ')) return 'Quit to finish update';
  if (message.startsWith('Codex is busy')) return 'Codex busy, try later';
  // The in-use words open with the app's own name, so they are matched anywhere in the message.
  if (message.includes(' is in use (')) return 'In use, try later';
  if (message.startsWith('The download was blocked')) return 'Update it in the app';
  return RESULT.action_required[0];
};
// The cause a helper named for a row that did not simply finish: its cell says it in a few words
// instead of "Failed" or "Needs action". Rows from older helpers carry no diagnostics and keep the old words.
const CAUSE_WORDS = {
  auth_required: 'Sign-in needed', signin_needed: 'Sign-in needed', policy_blocked: 'Blocked by policy', shadowed: 'Another copy runs',
  wrong_prefix: 'Updated the wrong copy', not_writable: 'Folder not writable', lost_session_reply: 'T3 reply lost',
  t3_absent: 'T3 not installed', t3_not_ready: 'T3 not ready', t3_restart_pending: 'After T3 restarts',
  installer_failed: 'Installer failed',
};
const CAUSE_LINES = {
  auth_required: 'the app refused its sign-in', signin_needed: 'a new sign-in is needed', policy_blocked: 'an execution policy refused its launcher',
  shadowed: 'another copy comes first on PATH and runs instead',
  wrong_prefix: 'the installer changed a copy that is not the one in use', not_writable: 'the copy in use is in a folder this account cannot change',
  lost_session_reply: "T3's session reply never arrived", t3_absent: 'T3 is not installed here', t3_not_ready: "T3's server did not answer in time",
  t3_restart_pending: "T3's new server starts after this run", installer_failed: 'its installer failed', in_use: 'it is in use',
  timeout: 'a step ran out of time', unknown: 'not recognised',
};
const causeOf = (row) => {
  const cause = row?.diagnostics?.cause;
  return typeof cause === 'string' && Object.prototype.hasOwnProperty.call(CAUSE_LINES, cause) ? cause : '';
};
const seconds = (ms) => ms >= 60_000 ? `${Math.floor(ms / 60_000)}m ${String(Math.round((ms % 60_000) / 1000)).padStart(2, '0')}s` : ms >= 1000 ? `${(ms / 1000).toFixed(1)}s` : `${ms}ms`;
// "Cause: ... · ran cursor-agent · uses ~/x (T3 settings) · also ~/y 0.84.3 · update 0.7s · Installer output isn't saved; ..."
// Owner decision U13: installer output and command text are never saved or shown, even from an older row.
const diagnosticsWords = (row) => {
  const d = row?.diagnostics;
  if (!d || typeof d !== 'object') return '';
  const cause = causeOf(row);
  const words = [];
  if (cause && cause !== 'none') words.push(`Cause: ${CAUSE_LINES[cause]}${text(d.reason) ? ` (${d.reason})` : ''}`);
  if (text(d.tool) && d.tool !== 'unlisted') words.push(`ran ${d.tool}`);
  const owner = d.owner && typeof d.owner === 'object' ? d.owner : null;
  for (const item of Array.isArray(owner?.packages) ? owner.packages : [])
    words.push(`${text(item.package)} in ${text(item.prefix)} (${text(item.source) === 't3-config' ? 'what T3 runs' : text(item.source) === 'path' ? 'first on PATH' : text(item.source)})`);
  for (const item of Array.isArray(owner?.elsewhere) ? owner.elsewhere : [])
    words.push(`another ${text(item.package)} in ${text(item.prefix)}${text(item.version) ? ` is ${item.version}` : ''}`);
  if (owner && text(owner.executable)) words.push(`uses ${owner.executable}${owner.onPath === false ? ' (not on PATH)' : ''}${text(owner.firstOnPath) ? `; ${owner.firstOnPath}${text(owner.firstOnPathVersion) ? ` (${owner.firstOnPathVersion})` : ''} comes first on PATH` : ''}`);
  if (owner && text(owner.target)) words.push(owner.target === 't3-offer' ? "target from T3's offer" : "target from Google's release channel");
  if (Array.isArray(d.notes) && d.notes.length) words.push(`notes: ${d.notes.join(', ')}`);
  const phases = d.phases && typeof d.phases === 'object' ? Object.entries(d.phases).filter(([, ms]) => Number.isInteger(ms)) : [];
  if (phases.length) words.push(phases.map(([name, ms]) => `${name.replaceAll('_', ' ')} ${seconds(ms)}`).join(', '));
  if (cause && cause !== 'none')
    words.push(`Installer output isn't saved; cause: ${CAUSE_LINES[cause]}${Number.isInteger(d.exitCode) ? `, exit code ${d.exitCode}` : ''}`);
  return words.join(' · ');
};
const rowWord = (row, label) => {
  const cause = causeOf(row);
  if (CAUSE_WORDS[cause] && ['action_required', 'failed', 'unknown'].includes(row.status))
    return [CAUSE_WORDS[cause], row.status === 'failed' ? 'crit' : 'warn'];
  return row.status === 'unknown'
    ? [unknownWord(row, label), /timed out/i.test(text(row.message)) ? 'warn' : '']
    : row.status === 'action_required' ? [actionWord(row), 'warn']
      // A failed model-catalog refresh is a failure (the head counts it as one), and an updated binary says so.
      : isCatalogPending(row) ? [row.status === 'restart_failed' ? 'Updated, model refresh failed' : 'Model refresh failed', 'crit']
      : (RESULT[row.status] || ['Unknown result', '']);
};
// How long a computer has been on its current step ("45s", "3m 05s"); '' below the
// threshold or when the step's start is unknown, so short steps stay calm.
const phaseElapsed = (host, now, threshold) => {
  const since = validDate(host?.phaseSince) ? Date.parse(host.phaseSince) : NaN;
  const seconds = Math.floor((now - since) / 1000);
  if (!Number.isFinite(seconds) || seconds < Math.max(threshold, 1)) return '';
  return seconds < 60 ? `${seconds}s` : `${Math.floor(seconds / 60)}m ${String(seconds % 60).padStart(2, '0')}s`;
};
// The elapsed strings are the only view-model fields that move while a long step
// runs, and each 3-second status poll would otherwise rebuild the whole Accounts
// page for a changed "45s". Every elapsed read is taken at one 15-second tick, so
// identical polls push byte-identical JSON and the page is rebuilt at most once
// per tick while nothing else changes.
const ELAPSED_TICK_MS = 15_000;
export const elapsedTick = (now = Date.now()) => Math.floor(now / ELAPSED_TICK_MS) * ELAPSED_TICK_MS;
export function updateResultsView(job, now = Date.now()) {
  now = elapsedTick(now);
  const results = Array.isArray(job?.results) ? job.results.filter(row => row && typeof row === 'object') : [];
  const running = job?.state === 'running';
  const cancelling = running && job.cancelRequested === true;
  const count = status => results.filter(row => row.status === status).length;
  const failed = count('failed') + count('restart_failed');
  const unknown = count('unknown');
  const total = updateTotal(job);
  let headRuns;
  if (!job) headRuns = [run('No run yet. '), run('Update apps'), run(' in the header runs one.')];
  else if (running) headRuns = cancelling
    ? [run('Cancelling…', true), run(` · ${results.length} of ${total} done`)]
    : [run('Running now', true), run(` · ${results.length} of ${total} done`)];
  else {
    const when = validDate(job.finishedAt) ? job.finishedAt : job.startedAt;
    const parts = [`${results.length} ${results.length === 1 ? 'result' : 'results'}`];
    const updated = count('updated');
    if (updated) parts.push(`${updated} updated`);
    if (count('current')) parts.push(`${count('current')} current`);
    if (failed) parts.push(`${failed} failed`);
    if (count('action_required')) parts.push(`${count('action_required')} need action`);
    const catalog = results.filter(isCatalogPending).length;
    if (catalog) parts.push(`${catalog} ${catalog === 1 ? 'model' : 'models'} not yet registered`);
    if (count('held')) parts.push(`${count('held')} held`);
    if (count('skipped')) parts.push(`${count('skipped')} skipped`);
    if (unknown) parts.push(`${unknown} unknown`);
    if (job.cancelRequested === true) parts.push('cancelled');
    headRuns = [run('Last run '), run(validDate(when) ? relative(when, now) : 'time unknown', true),
      run(` · ${parts.join(', ')}`)];
  }
  // Every computer runs at once and reports its own progress (job.hosts). A job
  // saved before that ran the hosts in turn and only names activePlatform.
  const progress = job?.hosts && typeof job.hosts === 'object' ? job.hosts : null;
  const order = ['ubuntu', 'mac', 'windows'];   // the order a legacy job ran the hosts in
  const activeIndex = running ? order.indexOf(job.activePlatform) : -1;
  // A retry job names only the computers it reruns; the others are not "no results".
  const scope = job?.scope && typeof job.scope === 'object' ? job.scope : null;
  const hosts = job ? UPDATE_HOSTS.filter(([id]) => !scope || Array.isArray(scope[id])).map(([id, label, platform]) => {
    const rows = results.filter(row => row.platform === id);
    const items = rows.map((row, index) => {
      const [word, tone] = rowWord(row, label);
      const versions = text(row.previousVersion) && text(row.version) && row.previousVersion !== row.version ? `${row.previousVersion} to ${row.version}` : text(row.version) ? `version ${row.version}` : '';
      // An ACP adapters row has no single version: each of its parts names its own instead.
      const parts = (Array.isArray(row.parts) ? row.parts : []).filter(part => part && typeof part === 'object');
      return {
        key: `${id}|${text(row.appId) || index}`, app: text(row.appLabel) || text(row.appId) || 'App',
        result: row.status === 'updated' && text(row.version) && !parts.length ? `Updated to ${row.version}` : word, tone, running: false,
        tip: row.status === 'held' ? heldTip(row) : [text(row.message), heldOffer(row), parts.length ? parts.map(partWords).join(' · ') : versions, diagnosticsWords(row)].filter(Boolean).join(' · '),
      };
    });
    if (progress) {
      const host = progress[id] || {};
      const live = running && host.state === 'running';
      const current = live && UPDATE_APP_NAMES[host.currentApp];
      if (current) {
        const [word, verb] = host.phase === 'downloading' ? ['Downloading', 'downloading the new'] : host.phase === 'updating' ? ['Updating', 'updating'] : ['Checking', 'checking'];
        const took = phaseElapsed(host, now, host.phase === 'downloading' ? 0 : 10);
        items.push({ key: `${id}|current`, app: current, result: took ? `${word} · ${took}` : word, tone: 'run', running: true,
          tip: `${label} is ${verb} ${current} now${took ? ` (${took} so far)` : ''}` });
      } else if (live) {
        items.push({ key: `${id}|state`, app: rows.length ? 'More apps' : 'Checking the apps', result: 'Running', tone: 'run', running: true, tip: '' });
      } else if (!rows.length) {
        const waiting = running && host.state === 'waiting';
        items.push({ key: `${id}|state`, app: waiting ? 'Starting' : 'No results from this computer', result: '', tone: '', running: false, tip: '' });
      }
    } else if (!rows.length) {
      const index = order.indexOf(id);
      const state = running ? (index === activeIndex ? 'run' : index > activeIndex ? 'wait' : 'none') : 'none';
      items.push({ key: `${id}|state`, app: state === 'run' ? 'Checking the apps' : state === 'wait' ? 'Waiting for its turn' : 'No results from this computer',
        result: state === 'run' ? 'Running' : '', tone: state === 'run' ? 'run' : '', running: state === 'run', tip: '' });
    } else if (running && order.indexOf(id) === activeIndex) {
      items.push({ key: `${id}|more`, app: 'More apps', result: 'Running', tone: 'run', running: true, tip: '' });
    }
    return { id, label, platform, items };
  }) : [];
  return { shown: !!job, running, cancelling, retry: !running && (failed > 0 || unknown > 0), headRuns, hosts };
}

// ---------------------------------------------------------------- connection, the trusted local network and sign-in
// transportOf, TRANSPORT_TEXT, TRUSTED_NOTE and transportNote live in transport.mjs, so the frame's sign-in reads them
// without loading this module (re-exported below for its callers).

/** True when a GET /api/auth/network answer says whether the trust is on. */
const networkKnown = net => !!net && typeof net === 'object' && typeof net.trustLocalNetwork === 'boolean';

/**
 * "This connection: 192.168.10.20, trusted local network" (GET /api/auth/network or /check). Behind the
 * LAN HTTPS proxy (`connection.proxied`) the peer is the client the proxy saw, never LAN-trusted.
 */
export function networkView(net, check, transport, busyAct = '') {
  const source = net || (check ? { trustLocalNetwork: check.trustedLocalNetwork === true, connection: check.connection, canTurnOn: transport === 'loopback' } : null);
  if (!source) return { known: false, on: false, line: 'Not reported', note: '', act: '', actLabel: '', actEnabled: false, tip: '', busy: false };
  const on = source.trustLocalNetwork === true;
  const peer = text(source.connection?.peer) || 'unknown';
  const here = source.canTurnOn === true || transport === 'loopback';
  const proxied = source.connection?.proxied === true;
  const line = source.connection?.trusted === true ? `This connection: ${peer}, trusted local network`
    : here ? 'This connection: this computer'
      : proxied && transport === 'https' ? `This connection: ${peer}, encrypted through the HTTPS proxy`
        : transport === 'https' ? `This connection: ${peer}, encrypted`
          : `This connection: ${peer}, not trusted`;
  const note = on ? TRUSTED_NOTE
    : 'Local network trust is off. Password changes, keys, sign-in codes and tray pairing work only on the dashboard computer itself.';
  if (on) return { known: true, on, line, note, act: 'network-off', actLabel: 'Turn off', actEnabled: true, tip: 'Stop trusting the local network; it can be turned on again only from the dashboard computer.', busy: busyAct === 'network' };
  if (source.canTurnOn === true) return { known: true, on, line, note, act: 'network-on', actLabel: 'Turn on', actEnabled: true, tip: 'Trust plain HTTP from your home network and WireGuard addresses for passwords, keys and tray pairing.', busy: busyAct === 'network' };
  return { known: true, on, line, note: `${note} Turn it on there, in this section.`, act: '', actLabel: '', actEnabled: false, tip: '', busy: false };
}

const DEVICE_PLATFORM = { mac: ['apple', 'Mac'], windows: ['windows', 'Windows'] };
export function devicesView(devices, now) {
  return (Array.isArray(devices) ? devices : []).filter(d => d && typeof d.id === 'string').map(d => {
    const [glyph, where] = DEVICE_PLATFORM[d.platform] || ['', 'Unknown computer'];
    const seen = validDate(d.lastSeenAt) ? `last seen ${relative(d.lastSeenAt, now)}${text(d.lastSeenAddress) ? ` from ${d.lastSeenAddress}` : ''}`
      : validDate(d.pairedAt) ? `paired ${relative(d.pairedAt, now)}, not seen since` : 'not seen since pairing';
    return {
      id: d.id, name: text(d.name) || `${where} tray`, platform: glyph,
      sub: `${where}${text(d.appVersion) ? ` · version ${d.appVersion}` : ''} · ${seen}`,
      tip: validDate(d.pairedAt) ? `Paired ${dateTime.format(new Date(d.pairedAt))}${validDate(d.idleExpiresAt) ? `; signed out if unused until ${dayFmt.format(new Date(d.idleExpiresAt))}` : ''}` : '',
      probe: `device:${d.id}`,
    };
  });
}

/** "30 days", "1 year": the session lifetime in the words Settings offers. */
export function lifetimeWord(days, hours = 0) {
  if (days === 1) return '1 day';
  if (days === 7) return '7 days';
  if (days === 30) return '30 days';
  if (days === 90) return '90 days';
  if (days === 365) return '1 year';
  if (Number.isInteger(hours) && hours > 0 && hours % 24 === 0) return lifetimeWord(hours / 24);
  if (Number.isInteger(hours) && hours > 0) return `${hours} hours`;
  return '7 days';
}
const LIFETIME_OPTIONS = [1, 7, 30, 90, 365];

function signinFacts(ctx, now) {
  const s = ctx.signin || {};
  const session = s.session || null;
  const hours = Number.isInteger(session?.sessionTimeoutHours) && session.sessionTimeoutHours > 0 ? session.sessionTimeoutHours
    : Number.isInteger(ctx.sessionHours) && ctx.sessionHours > 0 ? ctx.sessionHours : 168;
  const days = LIFETIME_OPTIONS.includes(session?.sessionLifetimeDays) ? session.sessionLifetimeDays
    : hours % 24 === 0 && LIFETIME_OPTIONS.includes(hours / 24) ? hours / 24 : 7;
  const lasts = lifetimeWord(days, hours);
  const host = text(ctx.host) || 'this dashboard';
  const transport = ctx.transport || 'http';
  const ends = session && validDate(session.expiresAt) ? Date.parse(session.expiresAt)
    : finite(ctx.signedInAt) ? ctx.signedInAt + hours * 3_600_000 : null;
  const others = session && Number.isInteger(session.otherBrowsers) ? session.otherBrowsers : null;
  const env = session?.managedBy === 'env';
  const secure = session ? session.secureTransport === true : (ctx.check?.secureTransport === true);
  const pw = s.pw || {};
  const network = networkView(s.network, ctx.check, transport, s.busy);
  const devices = devicesView(s.devices, now);
  const pairedCount = Array.isArray(s.devices) ? devices.length : null;
  const pwBlocked = env ? 'The password comes from environment variables on the dashboard computer, so it is changed there.'
    : !secure ? (network.on
      ? 'This connection is not on your trusted local network, so the password cannot be changed from here.'
      : 'Password changes need a trusted connection. Turn on local network trust above from the dashboard computer, or change it there.')
      : '';
  return {
    username: text(session?.username) || text(ctx.username) || 'Not reported',
    connection: TRANSPORT_TEXT[transport](host),
    session: ends && ends > now ? `ends in ${duration(ends - now)}` : `lasts ${lasts}`,
    sessionSub: ends && ends > now ? `sessions last ${lasts}` : '',
    sessionTip: ends && ends > now ? `This session ends ${dateTime.format(new Date(ends))}` : `Sessions on this dashboard end after ${lasts} without use`,
    lifetime: {
      value: String(days),
      enabled: !!session && s.busy !== 'lifetime',
      busy: s.busy === 'lifetime',
      tip: session ? 'How long a signed-in browser stays signed in without use. Browsers already signed in keep their own session.' : 'The server did not report the session',
    },
    othersText: others === null ? 'Not reported' : others === 0 ? 'None signed in' : `${others} signed in`,
    othersEnabled: others !== null && others > 0 && s.busy !== 'others',
    othersBusy: s.busy === 'others',
    othersTip: others === null ? 'The server did not report other browsers' : 'Sign out every other browser signed in to this dashboard; this one stays signed in.',
    passwordWhen: session && validDate(session.passwordChangedAt) ? `changed ${dayFmt.format(new Date(session.passwordChangedAt))}` : session ? 'not changed here yet' : '',
    passwordCan: !!session && !pwBlocked,
    passwordNote: pwBlocked,
    passwordOpen: pw.open === true && !pwBlocked,
    passwordBusy: pw.busy === true,
    passwordDone: pw.done === true,
    passwordField: text(pw.field),
    passwordError: text(pw.error),
    passwordNonce: Number.isInteger(pw.nonce) ? pw.nonce : 0,
    passwordOthers: others && others > 0 ? `(${others} signed in)` : '(none signed in)',
    strength: { ...passwordStrength(''), matches: false, ...(pw.strength || {}) },
    devices,
    devicesNote: !Array.isArray(s.devices) ? 'The paired-device list could not be read safely.'
      : 'No tray apps are paired. A tray pairs itself the first time you sign in on it.',
    devicesKnown: Array.isArray(s.devices),
    revokeBusy: text(s.busy).startsWith('revoke:') ? text(s.busy).slice(7) : '',
    revokeAllEnabled: (pairedCount === null || pairedCount > 0 || (others ?? 0) > 0) && s.busy !== 'all',
    revokeAllBusy: s.busy === 'all',
    signOutBusy: s.busy === 'logout',
    network,
    pairingNote: [run('How pairing works.', true), run(" Each tray trades the password once, over a trusted connection, for its own device token, so changing the password doesn't break it. A tray keeps its current sign-in until its token works. Revoke a tray to sign it out.")],
  };
}
function connectionFacts(ctx) {
  const transport = ctx.transport || 'http';
  const session = ctx.signin?.session;
  const days = session?.sessionLifetimeDays;
  const hours = session?.sessionTimeoutHours ?? ctx.sessionHours ?? 168;
  const trusted = networkKnown(ctx.signin?.network) ? ctx.signin.network.trustLocalNetwork === true : ctx.check?.trustedLocalNetwork === true;
  return [
    { label: 'Dashboard', value: text(ctx.origin) || 'Unknown', mono: true },
    { label: 'Transport', value: transport === 'https' ? 'HTTPS' : transport === 'loopback' ? 'This computer only' : trusted ? 'Plain HTTP on your trusted local network' : 'Plain HTTP on your network' },
    { label: 'Tray sign-in', value: 'Device tokens; each paired tray is listed below', mono: false },
    { label: 'Sessions', value: `end after ${lifetimeWord(days || 0, hours)} without use`, mono: false },
  ];
}

// ---------------------------------------------------------------- one account's Show on dashboard / Show in tray
/**
 * The two switches on an account row. They are independent: "Show on dashboard" reads only
 * `settings.hiddenAccountIds` and "Show in tray" only `settings.trayHiddenAccountIds`, so all four combinations
 * (shown in both, hidden only from the dashboard, hidden only from the tray, hidden from both) are drawn as saved.
 * A server without the tray list draws "Show in tray" off and flat with its reason. While the account's provider is
 * hidden on a surface (`providerDashHidden`, `providerTrayHidden`), that surface's switch is drawn flat with its saved
 * value kept, because the provider's switch wins there; the other surface's switch is not affected.
 */
export function accountSwitches(id, { idsKnown, hiddenIds, trayIdsKnown, trayHiddenIds, visibilityOk, visWaiting, providerDashHidden = false, providerTrayHidden = false }) {
  const shownDash = !hiddenIds.has(id);
  const shownTray = trayIdsKnown ? !trayHiddenIds.has(id) : true;
  const withProvider = 'Hidden with its provider. Turn the provider\'s switch on first.';
  return {
    shownDash,
    shownTray,
    dashEnabled: idsKnown && visibilityOk && !providerDashHidden && !visWaiting('acct-show:'),
    trayAcctEnabled: trayIdsKnown && visibilityOk && !providerTrayHidden && !visWaiting('acct-tray:'),
    // the tips do not depend on the state: a tip stays on screen while the pointer rests after a click
    dashTip: !visibilityOk ? 'The saved choices could not be read safely, so changing them waits for the next refresh.'
      : providerDashHidden ? withProvider
      : 'Show this account on the dashboard. The trays keep their own switch.',
    trayAcctTip: !trayIdsKnown ? 'Hiding one account in the trays is not on this server yet.'
      : !visibilityOk ? 'The saved choices could not be read safely, so changing them waits for the next refresh.'
      : providerTrayHidden ? withProvider
      : 'Show this account in the Mac and Windows trays. The dashboard keeps its own switch.',
  };
}

// ---------------------------------------------------------------- the page
/**
 * ctx: { now, profiles, platform, antigravityInventory, antigravityAuto, refreshSeconds, refreshKnown, updateJob,
 *        username, host, origin, transport, sessionHours, signedInAt, serverVersion, openProgress,
 *        registry (GET /api/accounts/registry), flows ({provider: state}), lines ({rowId|trash:id: state}),
 *        busyAct, visPending (visibility saves waiting), check (GET /api/auth/check),
 *        signin ({ session, devices, network, pw, busy }) }
 */
export function accountsViewModel(data, ctx = {}) {
  const now = ctx.now ?? Date.now();
  const registryAccounts = Array.isArray(ctx.registry?.accounts) ? ctx.registry.accounts : [];
  const c = { ...ctx, now, data, registry: new Map(registryAccounts.map(account => [account.id, account])) };
  const accounts = Array.isArray(data?.accounts) ? data.accounts : [];
  const settings = data?.settings || {};
  const serverHidden = new Set(Array.isArray(settings.hiddenProviders) ? settings.hiddenProviders : []);
  const trayKnown = Array.isArray(settings.trayHiddenProviders);
  const trayHidden = new Set(trayKnown ? settings.trayHiddenProviders : []);
  // each account's own switches: the dashboard list and the tray list, read separately and never mixed
  const idsKnown = Array.isArray(settings.hiddenAccountIds);
  const hiddenIds = new Set(idsKnown ? settings.hiddenAccountIds : []);
  const trayIdsKnown = Array.isArray(settings.trayHiddenAccountIds);
  const trayHiddenIds = new Set(trayIdsKnown ? settings.trayHiddenAccountIds : []);
  const visibilityOk = settings.visibilityAvailable !== false;
  // Every provider's rows and switch state, even for a provider or account hidden on Home.
  const home = dashboardViewModel(data, { ...c, refreshing: false, includeHidden: true });
  const homeRows = new Map(home.sections.flatMap(section => section.rows.map(row => [row.id, row])));
  // GET /api/auth/network (read with the block, and after Turn off) is newer than the check read at sign-in
  const trustNote = (networkKnown(c.signin?.network) ? c.signin.network.connection?.trusted === true : c.check?.connection?.trusted === true) ? TRUSTED_NOTE : '';
  const visWaiting = prefix => (Array.isArray(c.visPending) ? c.visPending : []).some(key => String(key).startsWith(prefix));

  const providers = PROVIDER_REGISTRY.map(entry => {
    const def = ACCOUNT_KINDS[entry.id];
    const server = providerEntry(data, entry.id);
    const mine = accounts.filter(account => account.provider === entry.id);
    // accounts the registry lists that the dashboard has no row for yet (a profile created a moment ago). A discover
    // entry is never one: the server shows it unless its stored keys already have rows (OpenCode Go reads each
    // stored key as its own row, card OCG1) or another entry reads the same key, so it never gets a stand-in.
    for (const reg of registryAccounts) if (reg.provider === entry.id && reg.credential?.kind !== 'discover' && reg.credential?.kind !== 'stored-key' && !mine.some(account => account.id === reg.id)) {
      mine.push({ id: reg.id, provider: reg.provider, email: reg.email, label: reg.label, plan: null, platform: reg.platform, status: 'needs_sign_in', windows: [], capabilities: {}, lifecycle: reg.lifecycle });
    }
    const hiddenServer = serverHidden.has(entry.id);
    const rows = mine.map(account => {
      const homeRow = homeRows.get(account.id);
      const reg = c.registry.get(account.id) || null;
      // L3: name the computer once; the key digest in the email line tells the rows apart.
      const [src, srcSub] = !reg && storedKeyEntry(account, c) ? [`Key stored on ${hostLabel(account)}`, ''] : sourceLines(entry.id, account, reg);
      const { status, sampled: sampledLine, sampledTip: sampledLineTip } = rowStatus(account, now, reg);
      // a Claude Open in progress (claude-open.mjs) takes the "sampled" line while it runs
      const opening = entry.id === 'claude' && c.openProgress instanceof Map ? c.openProgress.get(homeRow?.profile || text(account.capabilities?.claudeProfileId)) : null;
      const sampled = opening?.text || sampledLine;
      const sampledTip = opening?.text || sampledLineTip;
      // The name is the heading (`email`, kept as the row's heading key) and the email the line under it.
      const shown = accountName(account);
      const email = shown.heading;
      const meta = planLabel(text(account.plan), account.provider);
      const line = c.lines?.[account.id];
      return {
        id: account.id, provider: entry.id, email, subEmail: shown.email, meta, srcInline: src, status, sampled, sampledTip, src, srcSub,
        label: shown.named ? text(account.label) : '',
        // Email beside the name only where the provider reports none: a registry account (OpenCode Go keys,
        // API-key providers, Cursor). Claude, Codex and Antigravity report their own.
        canEmail: !!reg && !text(account.email) && !['claude', 'codex', 'antigravity'].includes(entry.id),
        ownerEmail: text(account.email) ? '' : text(account.ownerEmail),
        canRename: (entry.id === 'claude' && account.id === `claude:${text(account.capabilities?.claudeProfileId)}` && !!text(account.capabilities?.claudeProfileId)) || entry.id === 'codex' || !!reg || (entry.id === 'antigravity' && !!text(account.capabilities?.antigravityProfileId)),
        profile: homeRow?.profile || '',
        actions: rowActions(entry.id, account, homeRow, c),
        line: lineView(account.id, email, line),
        gone: line?.kind === 'removing',
        ...accountSwitches(account.id, {
          idsKnown, hiddenIds, trayIdsKnown, trayHiddenIds, visibilityOk, visWaiting,
          providerDashHidden: hiddenServer, providerTrayHidden: trayKnown && trayHidden.has(entry.id),
        }),
      };
    });
    const count = rows.length;
    const addGate = gate(server, 'add', entry.id);
    const needs = entry.id === 'antigravity' && !addGate.live ? `Needs setup: ${addGate.reason}` : '';
    const wsCap = hasWebSessionCap(server);
    const kindLabel = wsCap && entry.id === 'qwen' ? 'Pasted console session'
        : def.kindLabel;
    const how = needs || (wsCap && entry.id === 'qwen'
      ? 'Paste a Qwen console Cookie header once on a trusted connection; the dashboard reads usage directly over HTTPS.'
      : wsCap && entry.id === 'muse'
        ? 'Paste a dev.meta.ai Cookie header once on a trusted connection for portal quota; never paste a dca: CLI token.'
        : wsCap && entry.id === 'opencode-go'
          ? 'API keys for Go usage; paste an opencode.ai/console Cookie header on a key’s row once for its Zen prepaid wallet.'
          : def.how);
    return {
      id: entry.id, label: entry.longLabel, kindLabel, kindIcon: def.icon, count,
      countText: `${count} ${count === 1 ? 'account' : 'accounts'}`,
      column: COL_A.includes(entry.id) ? 'a' : 'b',
      visible: !hiddenServer,
      hiddenNote: hiddenServer ? 'Hidden on the dashboard' : '',
      toggleEnabled: visibilityOk && !visWaiting('show:'),
      toggleTip: visibilityOk ? 'Saved on the dashboard: every browser follows this choice.' : 'The saved choices could not be read safely, so changing them waits for the next refresh.',
      trayVisible: trayKnown ? !trayHidden.has(entry.id) : true,
      trayEnabled: trayKnown && visibilityOk && !visWaiting('tray:'),
      trayComing: !trayKnown,
      trayTip: trayKnown ? 'Saved on the dashboard: the Mac and Windows trays follow this choice.' : 'Showing or hiding a provider in the trays is not on this server yet.',
      slots: def.slots, actsMin: def.actsMin,
      how, needs: !!needs, foot: footActions(entry.id, mine, c),
      empty: count ? '' : `No ${entry.label} accounts yet.`,
      // data lets a row-bound flow name its account ("Paste wallet session for ...", device pass r45)
      flow: flowView(entry.id, c.flows?.[entry.id], { now, trustNote, busyAct: c.busyAct, data }),
      trash: entry.id === 'claude' ? trashRows(ctx.registry?.trash, c, now) : [],
      rows,
    };
  });
  return {
    version: ACCOUNTS_VIEW_VERSION,
    loginsStep3: data?.loginsStep3 === true,
    accessMessage: c.check?.accessMode === 'open' ? 'Accounts & Settings needs dashboard sign-in: run `ai-account-center dashboard auth setup` on the dashboard computer.' : '',
    colA: providers.filter(p => p.column === 'a'),
    colB: providers.filter(p => p.column === 'b'),
    // The Settings "Home screen app" row (DESIGN-MOBILE.md 6.6): "chromium" | "ios" | "hidden". The
    // default is "hidden"; the phase-6 PWA wiring feeds this from device.mjs installRow().
    install: 'hidden',
    refresh: { seconds: Number.isInteger(c.refreshSeconds) ? c.refreshSeconds : 60, known: c.refreshKnown === true },
    timezone: timezoneView(c.prefs),
    cleanup: cleanupView(c.prefs),
    logSources: logSourcesView(c.prefs),
    update: updateResultsView(c.updateJob, now),
    signin: signinFacts(c, now),
    connection: connectionFacts(c),
    about: { version: text(c.serverVersion) ? `Version ${c.serverVersion}` : 'Daylight Atlas dashboard' },
  };
}

/** The time zones Settings offers (the server takes any IANA name; the list holds the common ones). */
export const TIME_ZONE_OPTIONS = [
  'America/New_York',
  'America/Chicago',
  'America/Denver',
  'America/Los_Angeles',
  'America/Anchorage',
  'Pacific/Honolulu',
  'Europe/London',
  'Europe/Paris',
  'Asia/Tokyo',
  'Australia/Sydney',
  'UTC',
];

/** The display time zone control: every displayed time and the analytics day buckets follow it. */
export function timezoneView(prefs) {
  const data = prefs?.data && typeof prefs.data === 'object' ? prefs.data : null;
  const value = typeof data?.timeZone === 'string' && data.timeZone ? data.timeZone : 'America/New_York';
  return {
    value,
    options: TIME_ZONE_OPTIONS.includes(value) ? TIME_ZONE_OPTIONS : [value, ...TIME_ZONE_OPTIONS],
    enabled: !!data && prefs?.busy !== 'timezone',
    busy: prefs?.busy === 'timezone',
    tip: 'Every displayed time and the analytics day buckets use this zone.',
  };
}

/** The usage-log tools Settings offers: what each extra location points at, and the hosts each tool scans on. */
export const LOG_SOURCE_TOOLS = [
  ['omp', 'OMP'],
  ['muse', 'Muse Code'],
  ['zcode', 'zcode'],
  ['claude-code', 'Claude Code'],
  ['codex', 'Codex'],
  ['jsonl', 'Generic JSONL'],
];
export const LOG_SOURCE_TOOL_LABEL = Object.fromEntries(LOG_SOURCE_TOOLS);
// Nas1 is a second Ubuntu computer (POSIX paths); a generic JSONL log is read on this computer only.
// The Settings host select shows these hosts' labels; the controller maps a label back to its id.
export const LOG_SOURCE_HOSTS = {
  omp: HOST_IDS,
  muse: HOST_IDS,
  zcode: HOST_IDS,
  'claude-code': HOST_IDS,
  codex: HOST_IDS,
  jsonl: ['ubuntu'],
};
/** A host the Settings select names by label ("Nas1") or id ("nas1") as its id; '' when it is neither. */
export function logSourceHostId(tool, host) {
  const hosts = LOG_SOURCE_HOSTS[tool] || [];
  return hosts.includes(host) ? host : hosts.find(id => platformLabel(id) === host) || '';
}
export const LOG_SOURCE_PATH_HINT = {
  omp: 'an OMP session-root folder',
  muse: 'a Muse sessions folder',
  zcode: 'a zcode database file',
  'claude-code': 'a Claude projects folder',
  codex: 'a Codex home folder (holding sessions)',
  jsonl: 'a folder of .jsonl files',
};

/** One saved generic mapping as readable text (`timestamp: ts, model: model`). */
export function logSourceMappingSummary(mapping) {
  if (!mapping || typeof mapping !== 'object' || Array.isArray(mapping)) return '';
  return ['timestamp', 'model', 'inputTokens', 'outputTokens', 'cost']
    .filter(key => typeof mapping[key] === 'string' && mapping[key])
    .map(key => `${key}: ${mapping[key]}`)
    .join(', ');
}

/** The extra usage-log locations: the saved list with remove, plus the add form's options. */
export function logSourcesView(prefs) {
  const data = prefs?.data && typeof prefs.data === 'object' ? prefs.data : null;
  const saved = Array.isArray(data?.usageLogSources) ? data.usageLogSources : [];
  return {
    nonce: prefs?.logSourcesNonce || 0,
    sources: saved.map(entry => ({
      id: typeof entry?.id === 'string' ? entry.id : '',
      tool: typeof entry?.tool === 'string' ? entry.tool : '',
      toolLabel: LOG_SOURCE_TOOL_LABEL[entry?.tool] || String(entry?.tool ?? ''),
      host: typeof entry?.host === 'string' ? entry.host : '',
      hostLabel: typeof entry?.host === 'string' && entry.host ? platformLabel(entry.host) : '',
      path: typeof entry?.path === 'string' ? entry.path : '',
      mapping: logSourceMappingSummary(entry?.fieldMapping),
    })),
    tools: LOG_SOURCE_TOOLS.map(([tool, label]) => ({ tool, label })),
    hosts: { ...LOG_SOURCE_HOSTS },
    hostLabels: Object.fromEntries(Object.entries(LOG_SOURCE_HOSTS).map(([tool, ids]) => [tool, ids.map(platformLabel)])),
    hints: { ...LOG_SOURCE_PATH_HINT },
    enabled: !!data && prefs?.busy !== 'logsources',
    busy: prefs?.busy === 'logsources',
    error: typeof prefs?.logSourcesError === 'string' ? prefs.logSourcesError : '',
    tip: 'Built-in locations are always scanned. Each extra adds one more usage-log location for that tool on that host; collectors read it from the next refresh.',
  };
}

/** The history snapshot cleanup: automatic retention after each copy plus "Clean up now". */
export function cleanupView(prefs) {
  const data = prefs?.data && typeof prefs.data === 'object' ? prefs.data : null;
  const busy = prefs?.busy === 'cleanup-auto' || prefs?.cleanupBusy === true;
  return {
    auto: data?.snapshotCleanup?.auto !== false,
    enabled: !!data && !busy,
    busy,
    note: typeof prefs?.cleanupNote === 'string' ? prefs.cleanupNote : '',
    tip: 'After each history copy, the newest 3 snapshot folders per profile stay and older ones the dashboard created are deleted.',
  };
}

// ---------------------------------------------------------------- the Home screen app row (DESIGN-MOBILE.md 6.6)
/**
 * The Settings > "Home screen app" row's state. `mode` is the Accounts view's `install` field
 * ("chromium" | "ios" | "hidden"), fed by public/device.mjs `installRow()` (phase 6): "chromium" once this
 * browser captured a beforeinstallprompt, "ios" on iPhone / iPad Safari that is not already standalone,
 * "hidden" everywhere else (including standalone). `installView` holds the row's exact words and whether it
 * carries the Install button; "hidden" (the default, also on an older view) renders no row.
 */
export function installView(mode) {
  if (mode === 'chromium') {
    return { mode, button: 'Install app', text: 'Install AI Account Center as an app on this device.' };
  }
  if (mode === 'ios') {
    return { mode, button: '', text: 'In Safari, open the Share menu, then choose Add to Home Screen.' };
  }
  return { mode: 'hidden', button: '', text: '' };
}

// ---------------------------------------------------------------- the refresh slider (log scale, 30 s to 60 min)
export const REFRESH_SNAPS = [30, 60, 120, 300, 600, 900, 1800, 3600];
const LMIN = Math.log(30), LMAX = Math.log(3600);
export const refreshPosition = seconds => (Math.log(Math.min(3600, Math.max(30, seconds))) - LMIN) / (LMAX - LMIN);
/** A slider position (0..1) to whole seconds, snapping to the marks within 3.5% of the track. */
export function refreshFromPosition(position) {
  const x = Math.min(1, Math.max(0, Number(position) || 0));
  const near = REFRESH_SNAPS.find(seconds => Math.abs(refreshPosition(seconds) - x) < 0.035);
  return near ?? Math.min(3600, Math.max(30, Math.round(Math.exp(LMIN + x * (LMAX - LMIN)))));
}
