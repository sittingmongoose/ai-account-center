import { lazyFormat } from './time-format.mjs';
// The sign-in page's words and rules (c-daylight-atlas/app-auth.js). The sign-in page's own copy is Rust now
// (leptos/src/session/words.rs); this module's remaining callers are the dashboard controller (remembered lifetime,
// ended reason, forget on sign-out) and accounts-view.mjs. Covered by tests/auth-view.test.mjs.
//
// What the server says (CONTRACT-auth-devices sections 4 and 10, the round-2 CLIENT API SHEET):
// - GET /api/auth/check: accessMode open | login | setup, authenticated, username, signedOutReason ('revoked'
//   after "sign out other browsers" or a password change elsewhere), setupCodeRequired, secureTransport,
//   trustedLocalNetwork and connection { peer, trusted }.
// - GET /api/auth/setup: enabled, configured, sessionTimeoutHours, setupCodeRequired, managedBy.
// - POST /api/auth/login: 200; 401 { code: 'invalid_credentials', triesLeft }; 429 { code: 'rate_limited',
//   retryAfterSeconds } with Retry-After; 400 and 500 without a code. express-rate-limit also adds
//   RateLimit-Remaining and RateLimit-Policy ("5;w=900"). Five tries per 15 minutes per address.
// - POST /api/auth/setup: 201, or 403 secure_transport_required / setup_code_required / setup_code_invalid
//   (+ triesLeft), 400 invalid_username / weak_password, 409 already_configured / managed_by_env, 429.

const clock = lazyFormat({ hour: 'numeric', minute: '2-digit' });
const bytes = value => new TextEncoder().encode(value).length;

/** Password strength, a hint and never a gate (the server's rule is 8 code points to 72 bytes). lv 0..5. */
export function strength(password) {
  const pw = String(password || '');
  if (!pw) return { lv: 0, pct: 0, word: '', hint: 'At least 8 characters. Longer is stronger.' };
  const len = Array.from(pw).length;
  const kinds = [/[a-z]/, /[A-Z]/, /[0-9]/, /[^A-Za-z0-9]/].filter(r => r.test(pw)).length;
  const plain = /^(.)\1+$/.test(pw) || /^(password|12345678|qwerty|letmein|admin)/i.test(pw);
  if (len < 8) return { lv: 1, pct: 14 + len * 2, word: 'Too short', hint: `${8 - len} more character${8 - len === 1 ? '' : 's'} needed` };
  if (bytes(pw) > 72) return { lv: 1, pct: 100, word: 'Too long', hint: 'Keep it within 72 bytes' };
  if (plain) return { lv: 2, pct: 30, word: 'Weak', hint: 'Easy to guess; avoid common words' };
  const score = (len >= 20 ? 3 : len >= 14 ? 2 : len >= 10 ? 1 : 0) + (kinds >= 3 ? 1 : 0) + (kinds >= 2 ? 0.5 : 0);
  if (score >= 3) return { lv: 5, pct: 100, word: 'Strong', hint: `${len} characters, ${kinds} kind${kinds === 1 ? '' : 's'}` };
  if (score >= 2) return { lv: 4, pct: 80, word: 'Good', hint: `${len} characters; 14 or more is stronger` };
  if (score >= 1) return { lv: 3, pct: 58, word: 'Fair', hint: 'Add length: a few words with dashes works well' };
  return { lv: 2, pct: 36, word: 'Weak', hint: 'Add length or mix letters, digits and symbols' };
}

/** First-run form check. Returns [field, message] for the first problem, or null. */
export function validateSetup({ username = '', password = '', confirm = '', code = '' } = {}, { codeRequired = false } = {}) {
  const user = String(username).trim();
  if (!/^[A-Za-z][A-Za-z0-9_-]{2,63}$/.test(user)) return ['user', 'Start the username with a letter; use 3 or more letters, numbers, - or _.'];
  if (Array.from(String(password)).length < 8) return ['pass', 'Use at least 8 characters for the password.'];
  if (bytes(String(password)) > 72) return ['pass', 'Keep the password within 72 bytes; bcrypt ignores the rest.'];
  if (confirm !== password) return ['confirm', "The confirmation doesn't match the password."];
  if (codeRequired) {
    const k = String(code).replace(/[^A-Za-z0-9]/g, '');
    if (!k) return ['code', 'Enter the setup code from the server. It proves you can reach that machine.'];
    if (k.length !== 8) return ['code', "That setup code isn't right. It has 8 letters and digits."];
  }
  return null;
}

const header = (headers, name) => { try { return headers?.get?.(name) ?? ''; } catch { return ''; } };
/** The limiter's window in minutes from RateLimit-Policy ("5;w=900"); 15 when it is not sent. */
export function limitWindowMinutes(headers) {
  const match = /w=(\d+)/.exec(header(headers, 'RateLimit-Policy'));
  const seconds = match ? Number(match[1]) : 900;
  return Math.max(1, Math.round(seconds / 60));
}
/** Tries left from RateLimit-Remaining, or null when the server does not say. */
export function triesLeft(headers) {
  const raw = header(headers, 'RateLimit-Remaining');
  const n = raw === '' || raw === null ? NaN : Number(raw);
  return Number.isInteger(n) && n >= 0 ? n : null;
}
export function triesLine(left, windowMinutes = 15) {
  if (left === null || left === undefined) return '';
  if (left === 0) return `That was the last try; the next one pauses sign-in for ${windowMinutes} minutes.`;
  return `${left} ${left === 1 ? 'try' : 'tries'} left before sign-in pauses for ${windowMinutes} minutes.`;
}
/** Seconds to wait from Retry-After (or RateLimit-Reset); null when the server does not say. */
export function retrySeconds(headers) {
  for (const name of ['Retry-After', 'RateLimit-Reset']) {
    const raw = header(headers, name);
    if (!raw) continue;
    const n = Number(raw);
    if (Number.isFinite(n) && n > 0) return Math.ceil(n);
    const at = Date.parse(raw);
    if (Number.isFinite(at)) return Math.max(1, Math.ceil((at - Date.now()) / 1000));
  }
  return null;
}
/** The rate-limited banner: "Try again in 15 minutes", the clock time it opens, and the countdown's start. */
export function limitedView(seconds, now = Date.now()) {
  if (!Number.isInteger(seconds) || seconds <= 0) {
    return { title: 'Try again later', body: 'Too many tries from this address. Sign-in opens again after a short pause.', until: '', seconds: 0 };
  }
  const minutes = Math.ceil(seconds / 60);
  const title = seconds < 60 ? `Try again in ${seconds} seconds` : `Try again in ${minutes} ${minutes === 1 ? 'minute' : 'minutes'}`;
  const until = clock.format(new Date(now + seconds * 1000));
  return { title, body: 'Too many tries from this address. Sign-in opens again at', until, seconds };
}

const SESSION_KEY = 'aac-signed-in-at';
const SEEN_KEY = 'aac-session-seen-at';
const LIFETIME_KEY = 'aac-session-hours';
/**
 * The session lifetime in hours as this browser last learned it while signed in (Settings). The server tells a
 * signed-out visitor behind the LAN proxy nothing about it, so the sign-in page uses this instead of a guess.
 */
export function rememberSessionHours(storage, hours) {
  if (!Number.isInteger(hours) || hours <= 0) return;
  try { storage?.setItem(LIFETIME_KEY, String(hours)); } catch {}
}
/** The remembered session lifetime in hours, or 0 when this browser never learned it. */
export function rememberedSessionHours(storage) {
  try { const n = Number(storage?.getItem(LIFETIME_KEY)); return Number.isInteger(n) && n > 0 ? n : 0; } catch { return 0; }
}
/** Remember when this browser signed in (a per-viewer convenience), so the page can say a session ended. */
export function rememberSignIn(storage, now = Date.now()) {
  try { storage?.setItem(SESSION_KEY, String(now)); storage?.setItem(SEEN_KEY, String(now)); } catch {}
}
/** The last Analytics answers this browser keeps to show at once on the next visit (frame-analytics.mjs). */
export const ANALYTICS_SAVED_KEY = 'aac.analytics.saved.v1';
/** Signed out: the session's marks and the Analytics answers it kept leave this browser. */
export function forgetSignIn(storage) { try { storage?.removeItem(SESSION_KEY); storage?.removeItem(SEEN_KEY); storage?.removeItem(ANALYTICS_SAVED_KEY); } catch {} }
export function signedInAt(storage) {
  try { const n = Number(storage?.getItem(SESSION_KEY)); return Number.isFinite(n) && n > 0 ? n : null; } catch { return null; }
}
/** Remember the last time the server accepted this session: a session ends after its lifetime without use. */
export function rememberSeen(storage, now = Date.now()) { try { storage?.setItem(SEEN_KEY, String(now)); } catch {} }
/** The last time the server accepted this session, else when it signed in. */
export function lastSeenAt(storage) {
  try { const n = Number(storage?.getItem(SEEN_KEY)); if (Number.isFinite(n) && n > 0) return n; } catch {}
  return signedInAt(storage);
}
/**
 * When the server reports no session but this browser had one: why it ended. `at` is the last time the server
 * accepted the session. 'expired' once the session length has passed since then (sessions end after that long
 * without use), 'ended' before it, null when this browser never signed in.
 */
export function endedReason(at, hours = 168, now = Date.now()) {
  if (!Number.isFinite(at)) return null;
  // Without a known lifetime the page cannot say the session ran out.
  if (!Number.isInteger(hours) || hours <= 0) return 'ended';
  return now - at >= hours * 3_600_000 - 60_000 ? 'expired' : 'ended';
}
export function expiredBanner(reason, hours = 168) {
  if (reason === 'expired' && (!Number.isInteger(hours) || hours <= 0)) reason = 'ended';
  if (reason === 'revoked') {
    return { title: 'Signed out from another browser', body: 'This browser was signed out from another one, with Sign out other browsers, a password change or Sign out all devices. Sign in again to continue.' };
  }
  const lasts = hours >= 24 && hours % 24 === 0 ? (hours === 24 ? '1 day' : hours === 168 ? '7 days' : hours === 720 ? '30 days' : hours === 2160 ? '90 days' : hours === 8760 ? '1 year' : `${hours / 24} days`) : `${hours} hours`;
  return reason === 'expired'
    ? { title: `Signed out after ${lasts}`, body: `Sessions on this dashboard end after ${lasts} without use. Your trays stayed connected.` }
    : { title: 'Your session ended', body: 'The dashboard signed this browser out before its session ran out, for example after a password change or with Remember me off. Your trays stayed connected.' };
}

/**
 * The Slint sign-in value: "user\\npassword\\n1|0" (Remember me). Two parts remember, as before;
 * single-line fields never hold a newline.
 */
export function parseLoginValue(value) {
  const parts = String(value ?? '').split('\n');
  return {
    username: (parts[0] || '').trim(),
    password: parts[1] || '',
    remember: parts.length < 3 || parts[2] !== '0',
  };
}

/** Tries left after a refused sign-in: the answer's `triesLeft`, else the limiter's RateLimit-Remaining header. */
export function triesFrom(error) {
  const n = error?.payload?.triesLeft;
  return Number.isInteger(n) && n >= 0 ? n : triesLeft(error?.headers);
}
/** Seconds to wait after a 429: the answer's `retryAfterSeconds`, else Retry-After. */
export function retryFrom(error) {
  const n = error?.payload?.retryAfterSeconds;
  return Number.isFinite(n) && n > 0 ? Math.ceil(n) : retrySeconds(error?.headers);
}

/**
 * The words for a refused sign-in that is not a wrong password or a pause: a 400, a 500 or an unknown answer.
 * A 500 never counts as a wrong password.
 */
export function loginFailure(error) {
  if (error?.status === 500 || error?.status === 502 || error?.status === 503) return 'Sign-in failed on the dashboard. Try again.';
  if (error?.network) return 'The dashboard did not answer. Check the connection and try again.';
  if (error?.status === 400) return 'Enter your username and password.';
  return 'Sign-in failed. Try again.';
}

// The offline screen retries while it is visible (DESIGN-MOBILE.md 4.6).
export const OFFLINE_RETRY_SECONDS = 15;

/**
 * The words of the offline card (4.6): the launch could not reach /api (the shell came from the
 * service-worker cache), so no readings exist and nothing is invented. `meta` names the last try and
 * the retry cadence.
 */
export function offlineView(host, triedAt, now = Date.now()) {
  return {
    title: "Can't reach the dashboard",
    strong: String(host || ''),
    body: 'did not answer. Check this device\'s connection, or that the dashboard computer is awake.',
    meta: `Last tried ${clock.format(new Date(triedAt))} · trying again every ${OFFLINE_RETRY_SECONDS} s`,
  };
}

/** The first-run form's refusals in plain words: [field, message]. */
export function setupFailure(error, check = null) {
  const code = error?.payload?.code;
  if (code === 'setup_code_required' || code === 'setup_code_invalid') {
    const left = Number.isInteger(error?.payload?.triesLeft) ? error.payload.triesLeft : null;
    return ['code', `That setup code isn't right. It has 8 letters and digits.${left === null ? '' : left === 0 ? ' That was the last try before a 15-minute pause.' : ` ${left} ${left === 1 ? 'try' : 'tries'} left.`}`];
  }
  if (code === 'secure_transport_required') {
    return ['', check?.trustedLocalNetwork === true
      ? 'This address is not on your trusted local network. Set up sign-in from your home network, or on the dashboard computer itself.'
      : 'Setting up from another computer needs local network trust, which is off. Set up sign-in on the dashboard computer itself, or run ai-account-center dashboard auth setup there.'];
  }
  if (code === 'invalid_username') return ['user', 'Start the username with a letter; use 3 or more letters, numbers, - or _.'];
  if (code === 'weak_password') return ['pass', error?.payload?.reason === 'too_long' ? 'Keep the password within 72 bytes; bcrypt ignores the rest.' : 'Use at least 8 characters for the password.'];
  if (code === 'managed_by_env') return ['', 'The sign-in comes from environment variables on the dashboard computer, so it is set up there.'];
  if (code === 'rate_limited') return ['code', 'Too many tries from this address. Wait 15 minutes, then try again.'];
  if (error?.status >= 500) return ['', 'The sign-in could not be created on the dashboard. Try again.'];
  return ['', 'The sign-in could not be created. Try again.'];
}
