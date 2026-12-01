/**
 * Replay the M0 request/role inventory against a Rust TCP front door.
 * --cut exercises the shipped default. --cut-rust-only requires all selected native replies.
 * Unix cut modes require a parity-fixtures binary for the original synthetic app jobs.
 * --require-complete fails for any changed answer or explicit unmounted route.
 * A replay difference must be listed in m6-known-differences.json, and a listed row must still differ.
 * --route-group=<name> selects one worker-removal lane and implies --require-complete.
 * --composed-golden applies the platform's existing recorder overrides.
 * --record-windows-registry=<path> writes the two native Windows registry replies after parity checks.
 * --check-recording=<path> records the same rows without writing, then prints their hash and the committed
 *   file's hash and fails on any drifting row, so a recording cannot silently differ from what was reviewed.
 */
import assert from 'node:assert/strict';
import { isDeepStrictEqual } from 'node:util';
import { createHash, createHmac } from 'node:crypto';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import bcrypt from 'bcrypt';
import { WebSocket } from 'ws';
import { fixtureEnvironment, startRustFixture } from './m6-rust-fixture';

type Contract = {
  request: { method: string; path: string; role: string; body?: object };
  response: { status: number; body?: unknown; headers?: Record<string, string> };
};

const binary = path.resolve(process.argv[2] ?? '');
const mode = process.argv.includes('--cut-rust-only')
  ? 'cut-rust-only'
  : process.argv.includes('--cut')
    ? 'cut'
    : 'fixture';
const spec = import.meta.dir;
const routes = JSON.parse(await fs.readFile(path.join(spec, 'routes.json'), 'utf8')) as {
  path: string;
  method: string;
  roles: string[];
}[];
const groups = {
  'status-home': /^\w+ \/api\/(status(?:\/|$)|store\/status$|usage\/[^/]+$)/,
  resets: /^\w+ \/api\/accounts\/[^/]+\/reset-claims(?:\/|$)/,
  'store-usage-home': /^\w+ \/api\/(store\/status|usage\/[^/]+|views\/home)$/,
  store: /^\w+ \/api\/store\/status$/,
  status: /^\w+ \/api\/(status(?:\/|$)|scoreboard$)/,
  profiles:
    /^\w+ \/api\/(antigravity\/profiles|codex\/profiles|claude\/desktop-profiles|claude\/history-snapshots\/cleanup)(?:\/|$)/,
  analytics: /^\w+ \/api\/accounts\/analytics(?:\/|$)/,
  settings: /^\w+ \/api\/accounts\/(settings|preferences|visibility)$/,
  lifecycle:
    /^(?:PUT \/api\/accounts\/:id\/key|PATCH \/api\/accounts\/:id|\w+ \/api\/accounts\/(add|registry|signin-command|signin-jobs(?:\/.*)?|trash(?:\/.*)?|:id\/(?:open|remove|signin-again)))$/,
  collection: /^\w+ \/api\/accounts\/(dashboard|:id\/recheck)$/,
  'app-updates': /^\w+ \/api\/app-updates\//,
} satisfies Record<string, RegExp>;
const group =
  process.argv.find((arg) => arg.startsWith('--route-group='))?.split('=', 2)[1] ??
  (process.argv.includes('--group=reset-claims') ? 'resets' : undefined);
const registryOutput = process.argv
  .find((argument) => argument.startsWith('--record-windows-registry='))
  ?.slice('--record-windows-registry='.length);
const registryRecords: Record<string, Contract> = {};
/** The empty config.yaml the retired TypeScript loader wrote (createEmptyUnifiedConfig, schema 14). */
const EMPTY_CONFIG = {
  version: 14,
  accounts: {},
  profiles: {},
  logging: {
    enabled: true,
    level: 'info',
    rotate_mb: 10,
    retain_days: 7,
    redact: true,
    live_buffer_size: 250,
  },
  preferences: { theme: 'system', telemetry: false, auto_update: true },
  quota_management: {
    mode: 'hybrid',
    auto: {
      preflight_check: true,
      exhaustion_threshold: 5,
      tier_priority: ['ultra', 'pro', 'free'],
      cooldown_minutes: 5,
    },
    manual: { paused_accounts: [], forced_default: null, tier_lock: null },
    runtime_monitor: {
      enabled: true,
      normal_interval_seconds: 300,
      critical_interval_seconds: 60,
      warn_threshold: 20,
      exhaustion_threshold: 5,
      cooldown_minutes: 5,
    },
  },
  dashboard_auth: {
    enabled: false,
    username: '',
    password_hash: '',
    session_timeout_hours: 24,
    session_lifetime_days: 7,
  },
};
if (registryOutput !== undefined) {
  assert.equal(process.platform, 'win32', 'record the registry on native Windows');
  assert.equal(mode, 'cut-rust-only', 'record the native registry without the worker');
  assert.equal(group, 'lifecycle', 'run the complete lifecycle group when recording');
  assert(path.isAbsolute(registryOutput), 'record to an absolute scratch path');
  const inCheckout = path.relative(path.resolve(spec, '../..'), registryOutput);
  assert(
    path.isAbsolute(inCheckout) || inCheckout.startsWith('..' + path.sep),
    'record outside the checkout'
  );
}
const selectedRoutes = [...routes.entries()].filter(([, route]) => {
  if (group === undefined) return true;
  assert.equal(
    mode,
    (process.argv.some((arg) => arg.startsWith('--record-native=')) ||
      process.argv.some((arg) => arg.startsWith('--check-recording='))) &&
    process.env.AAC_RECORD_RUST_ONLY !== '1'
      ? 'cut'
      : 'cut-rust-only',
    'A worker-removal group replays worker-less, or records through the shipped cut.'
  );
  assert(Object.hasOwn(groups, group), `Unknown worker-removal group ${group}.`);
  return groups[group as keyof typeof groups].test(route.method + ' ' + route.path);
});
assert(selectedRoutes.length > 0, 'At least one M0 route is required.');
const composedGolden = process.argv.includes('--composed-golden');
const nativeReset = (method: string, route: string) =>
  mode !== 'fixture' && groups.resets.test(method + ' ' + route);
const overrides: Record<string, Contract> =
  composedGolden || mode !== 'fixture'
    ? JSON.parse(
        await fs.readFile(
          path.join(
            spec,
            'contract',
            `m0-composed-${process.platform === 'win32' ? 'windows' : 'unix'}.json`
          ),
          'utf8'
        )
      )
    : {};
// The native owner rows share the platform contract with the earlier composition rows.
// Cut boots always use those owners, including when the private worker starts.
const nativeStoreHomeRow = (method: string, route: string) =>
  method === 'GET' && groups['store-usage-home'].test(method + ' ' + route);
const nativeGroupRow = (method: string, route: string) =>
  (method === 'POST' && route === '/api/status/answers') ||
  (method === 'GET' &&
    (route === '/api/status' || route.startsWith('/api/status/') || route === '/api/scoreboard'));
const recordNative = process.argv
  .find((arg) => arg.startsWith('--record-native='))
  ?.slice('--record-native='.length);
assert.notEqual(recordNative, '', '--record-native needs an output path');
const checkRecording = process.argv
  .find((arg) => arg.startsWith('--check-recording='))
  ?.slice('--check-recording='.length);
assert.notEqual(checkRecording, '', '--check-recording needs a recorded file to compare against');
assert(
  recordNative === undefined || checkRecording === undefined,
  '--record-native writes a file; --check-recording compares against one'
);
const recording = recordNative !== undefined || checkRecording !== undefined;
if (recording) {
  assert.equal(mode, process.env.AAC_RECORD_RUST_ONLY === '1' ? 'cut-rust-only' : 'cut');
}
const recordedNative: Record<string, Contract> = {};
let nativeRecordingDeclines = 0;

const lifecycleOverrides: Record<string, Contract> =
  mode !== 'fixture' && process.platform === 'win32' && registryOutput === undefined
    ? JSON.parse(
        await fs.readFile(path.join(spec, 'contract', 'm0-lifecycle-windows.json'), 'utf8')
      )
    : {};
const root = await fs.mkdtemp(path.join(os.tmpdir(), 'aac-m6-contract-'));
const username = 'fixture-admin';
const password = 'fixture-password-only';
const credentials = { username, password };
const nonce = 'f'.repeat(32);
const hub = 'aacu_' + 'f'.repeat(43);
const environment = fixtureEnvironment(root);
if (mode !== 'fixture') {
  // The recorded registry fixture has no Codex CLI. Mask command discovery as well as homes.
  environment.CCS_CODEX_PATH = path.join(root, 'fixture-missing-codex');
}
if (mode !== 'fixture') {
  // Capture recorded the profile reads with these homes, and the strict Rust-only front door
  // reads the same Codex and Claude locations.
  Object.assign(environment, {
    // The capture mocked os.homedir() to the same fixture. The native process reads the
    // account home directly, so point it there rather than at the developer's own logins.
    HOME: root,
    USERPROFILE: root,
    APPDATA: path.join(root, 'AppData', 'Roaming'),
    LOCALAPPDATA: path.join(root, 'AppData', 'Local'),
    CODEX_HOME: path.join(root, '.codex'),
    CLAUDE_CONFIG_DIR: path.join(root, '.claude'),
    AAC_AGENT_VERBS: 'off',
    AAC_AGENT_TRANSPORT: 'off',
    AAC_STATUS_DOORBELL: 'off',
    AAC_STORE_SHARE_BACKUP_DIR: 'off',
    AAC_RUST_GROUP_RENEWAL: 'off',
    AAC_AGENT_REPORTS_DIR: path.join(root, 'reports'),
    AAC_PM_MAIL_REGISTRY_DIR: path.join(root, 'registry'),
    AAC_T3_STATE_DB: path.join(root, 'fixture-pins.sqlite'),
    ...(group === undefined || group === 'app-updates'
      ? { AAC_RUST_CUT_APP_UPDATES_FIXTURE: '1' }
      : {}),
  });
}
if (mode !== 'fixture') {
  Object.assign(environment, {
    AAC_RUST_CUT_NATIVE_ROUTES:
      mode === 'cut-rust-only' ? 'on' : (environment.AAC_RUST_CUT_NATIVE_ROUTES ?? 'off'),
    AAC_RUST_GROUP_APP_UPDATES: 'on',
    AAC_RUST_GROUP_COLLECTION: 'on',
  });
}

function normalize(value: unknown, key = '', nativeRoute?: string): unknown {
  if (value === undefined) return value;
  if (key === 'etag') return '<etag>';
  if (key === 'x-ccs-bar-token') return '<bar-proof>';
  // Apply live-field normalization only when the native Status fixture is selected.
  if (nativeRoute) {
    if (
      nativeRoute === '/api/views/home' &&
      key === 'commit' &&
      typeof value === 'string' &&
      /^[0-9a-f]{8}$/.test(value)
    )
      return '<build-commit>';
    if (
      ((nativeRoute === '/api/store/status' && key === 'lastSequence') ||
        (nativeRoute === '/api/status' && key === 'asOfMs')) &&
      typeof value === 'number' &&
      Number.isSafeInteger(value) &&
      value >= 0
    )
      return key === 'lastSequence' ? '<checkpoint-sequence>' : '<pin-time>';
    if (key === 'openedAt' || key === 'logs' || key === 'meta') return null;
    if (key === 'redbBytes' || key === 'redbStats') return null;
    if (key === 'instanceId' || key === 'integrity' || key === 'capture' || key === 'storageHealth')
      return null;
    if ((key === 'at' || key === 'now') && typeof value === 'number') return '<at-ms>';
    if ((key === 'ageSeconds' || key === 'cacheAgeSeconds') && typeof value === 'number')
      return '<elapsed-seconds>';
    if (key === 'cpu' || key === 'memory' || key === 'gpuPct') return null;
    if (key === 'disk' || key === 'warnings') return [];
  }
  if (key === 'retry-after' || key === 'retryAfterSeconds') {
    const seconds = Number(value);
    assert(Number.isInteger(seconds) && seconds >= 1 && seconds <= 900);
    return '<retry-after-seconds>';
  }
  if (typeof value === 'string' && key === 'set-cookie') {
    return value
      .replace(/^connect\.sid=[^;]+/, 'connect.sid=<session-cookie>')
      .replace(/Expires=[^;]+/i, 'Expires=<http-date>');
  }
  if (typeof value === 'string') {
    let text = value
      .replaceAll(root, '<fixture-home>')
      .replace(/dev_[0-9a-f]{16}/g, '<device-id>')
      .replace(/aacd_[A-Za-z0-9_-]{43}/g, '<device-token>')
      .replace(/\b\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d+)?Z\b/g, '<timestamp>');
    if (nativeRoute)
      text = text
        .replace(/\b\d{1,2}:\d{2}\s?(?:AM|PM)\b/g, '<clock>')
        .replace(/\b(?:Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec) \d{1,2}\b/g, '<day>');
    if (path.sep === '\\' && text.startsWith('<fixture-home>')) text = text.replaceAll('\\', '/');
    return text;
  }
  if (Array.isArray(value)) return value.map((entry) => normalize(entry, '', nativeRoute));
  if (value && typeof value === 'object')
    return Object.fromEntries(
      Object.entries(value).map(([field, child]) => [field, normalize(child, field, nativeRoute)])
    );
  return value;
}

function send(base: string, endpoint: string, args: RequestInit = {}) {
  return fetch(base + endpoint, { ...args, redirect: 'manual', signal: AbortSignal.timeout(5000) });
}

async function roleHeaders(base: string, role: string) {
  const headers = new Headers({ origin: base, 'content-type': 'application/json' });
  if (role === 'session' || role === 'bar') {
    const login = await send(base, '/api/auth/login', {
      method: 'POST',
      headers,
      body: JSON.stringify(credentials),
    });
    assert.equal(login.status, 200, 'fixture browser login');
    await login.arrayBuffer();
    headers.set('cookie', login.headers.get('set-cookie')!.split(';')[0]);
    if (role === 'bar') headers.set('x-ccs-bar-nonce', nonce);
  } else if (role === 'device') {
    const pairing = await send(base, '/api/auth/devices/pair', {
      method: 'POST',
      headers,
      body: JSON.stringify({
        ...credentials,
        deviceName: 'Fixture device',
        platform: 'mac',
        installId: '00000000-0000-4000-8000-000000000001',
        appVersion: '0.0.0',
      }),
    });
    assert.equal(pairing.status, 201, 'fixture tray pairing');
    headers.set('authorization', 'Bearer ' + (await pairing.json()).token);
  } else if (role === 'hub') headers.set('authorization', 'Bearer ' + hub);
  return headers;
}

function upgrade(base: string, headers: Headers): Promise<number> {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(base.replace('http:', 'ws:') + '/ws', {
      headers: Object.fromEntries(headers),
      handshakeTimeout: 5000,
    });
    ws.on('error', (error) => {
      if (!error.message.includes('closed before')) reject(error);
    });
    ws.on('open', () => {
      resolve(101);
      ws.terminate();
    });
    ws.on('unexpected-response', (_request, response) => {
      resolve(response.statusCode!);
      response.resume();
      ws.terminate();
    });
  });
}

const counts = { match: 0, decline: 0, different: 0 };
const owned = { match: 0, failed: 0 };
const resets = { match: 0, failed: 0 };
const owns = (route: string) =>
  route.startsWith('/api/auth/') ||
  route.startsWith('/v0/management/') ||
  ['/{*splat}', '/api/bar/auth', '/api/health', '/ws'].includes(route);
const declined = new Set<string>();
const different: string[] = [];
/** One row per differing reply, keyed the way `m6-known-differences.json` names it. */
const differing = new Map<string, string[]>();
const expectedHeaders = [
  'content-type',
  'cache-control',
  'location',
  'retry-after',
  'etag',
  'vary',
  'set-cookie',
  'x-ccs-bar-token',
  'content-security-policy',
  'x-content-type-options',
  'referrer-policy',
  'cross-origin-resource-policy',
];

try {
  const ui = path.join(root, 'ui');
  await fs.mkdir(path.join(ui, 'app'), { recursive: true });
  await fs.writeFile(path.join(ui, 'app/index.html'), '<div id="aac-app-fixture"></div>');
  const auth = path.join(root, 'auth');
  await fs.mkdir(auth, { mode: 0o700 });
  await fs.writeFile(
    path.join(auth, 'usage-hub-key.json'),
    JSON.stringify({
      version: 1,
      keySha256: createHash('sha256').update(hub).digest('hex'),
      createdAt: '2026-01-01T00:00:00.000Z',
    }),
    { mode: 0o600 }
  );
  environment.AAC_RUST_UI_DIR = ui;
  delete environment.AAC_RUST_HUB_CACHE;
  await fs.writeFile(
    path.join(root, 'config.yaml'),
    JSON.stringify({
      ...EMPTY_CONFIG,
      dashboard_auth: {
        enabled: true,
        username,
        password_hash: await bcrypt.hash(password, 4),
        session_timeout_hours: 24,
      },
    }),
    { mode: 0o600 }
  );
  if (recording) {
    Object.assign(environment, {
      AAC_RUST_CUT_NATIVE_ROUTES: 'on',
      AAC_RUST_STORE: 'on',
      AAC_RUST_GROUP_STATUS: 'on',
      AAC_RUST_GROUP_SCOREBOARD: 'on',
      AAC_AGENT_REPORTS_DIR: path.join(root, 'reports'),
      AAC_PM_MAIL_REGISTRY_DIR: path.join(root, 'registry'),
    });
    await fs.mkdir(path.join(root, 'reports'), { recursive: true });
    await fs.mkdir(path.join(root, 'registry'), { recursive: true });
  }
  if (group === 'status-home' || group === 'status' || group === 'store-usage-home') {
    for (const key of Object.keys(environment))
      if (key.startsWith('AAC_RUST_') || key.startsWith('AAC_STORE')) delete environment[key];
    Object.assign(environment, {
      AAC_RUST_CUT_NATIVE_ROUTES: 'on',
      AAC_AGENT_REPORTS_DIR: path.join(root, 'reports'),
      AAC_PM_MAIL_REGISTRY_DIR: path.join(root, 'registry'),
      AAC_T3_STATE_DB: path.join(root, 'fixture-pins.sqlite'),
      AAC_AGENT_VERBS: 'off',
      AAC_AGENT_TRANSPORT: 'off',
      // Status and Home share the full replay's first-sample fixture. Home still
      // uses its own collection generation.
      ...(group === 'status-home' ? { AAC_RUST_CUT_FIXTURE_NO_STATUS_USAGE: '1' } : {}),
      ...(group === 'status'
        ? { AAC_RUST_GROUP_COLLECTION: 'off', AAC_STATUS_DOORBELL: 'off' }
        : {}),
    });
    // This corpus represents an unmounted reports share. A mounted, empty share gets
    // initialized by the Status owner and has different (available) sources.
    if (group === 'store-usage-home')
      await fs.mkdir(path.join(root, 'reports'), { recursive: true });
    await fs.mkdir(path.join(root, 'registry'), { recursive: true });
  }
  if (group === 'store-usage-home') {
    // Use the same local collection generation in the recording and replay.
    Object.assign(environment, {
      AAC_RUST_GROUP_HOME: 'on',
    });
  }
  if (group === undefined && mode !== 'fixture') {
    environment.AAC_RUST_GROUP_HOME = 'on';
    // Use the same unmounted Status reports fixture as the scoped replay. The
    // collection rows exercise their own samples elsewhere in this full run.
    environment.AAC_RUST_CUT_FIXTURE_NO_STATUS_USAGE = '1';
    await fs.mkdir(path.join(root, 'registry'), { recursive: true });
  }
  if (group === 'store') {
    for (const key of Object.keys(environment))
      if (key.startsWith('AAC_RUST_') || key.startsWith('AAC_STORE')) delete environment[key];
    Object.assign(environment, {
      AAC_RUST_CUT_NATIVE_ROUTES: 'on',
      AAC_RUST_STORE: 'on',
      AAC_AGENT_REPORTS_DIR: path.join(root, 'reports'),
      AAC_PM_MAIL_REGISTRY_DIR: path.join(root, 'registry'),
      AAC_AGENT_VERBS: 'off',
      AAC_AGENT_TRANSPORT: 'off',
    });
    await fs.mkdir(path.join(root, 'reports'), { recursive: true });
    await fs.mkdir(path.join(root, 'registry'), { recursive: true });
  }
  // M7: an empty private root with neither share override must still open its store. Records
  // with the overrides above, replays without them, and compares the two store statuses.
  if (process.env.AAC_M6_NO_SHARE_OVERRIDES === '1') {
    delete environment.AAC_AGENT_REPORTS_DIR;
    delete environment.AAC_PM_MAIL_REGISTRY_DIR;
  }
  if (group === 'resets') {
    Object.assign(environment, {
      CCS_HOME: root,
      AAC_RUST_GROUP_COLLECTION: 'off',
      AAC_RUST_GROUP_APP_UPDATES: 'off',
      AAC_RUST_CUT_APP_UPDATES_FIXTURE: '0',
      AAC_RUST_STORE: 'off',
      AAC_RUST_GROUP_WRITES: 'off',
      AAC_AGENT_TRANSPORT: 'off',
      AAC_AGENT_VERBS: 'off',
    });
  }
  if (group === 'analytics' && mode === 'cut-rust-only') {
    Object.assign(environment, {
      AAC_RUST_CUT_NATIVE_ROUTES: 'off',
      AAC_RUST_STORE: 'on',
      AAC_STORE: 'on',
    });
  }
  const boot = () =>
    startRustFixture(
      binary,
      root,
      environment,
      false,
      mode,
      process.platform === 'win32' && mode !== 'fixture' && group === undefined
    );
  let rust = await boot();
  try {
    if (group === 'analytics' && mode === 'cut-rust-only') {
      const headers = await roleHeaders(rust.url, 'session');
      const endpoint = '/api/accounts/analytics?platform=windows&range=7d';
      const response = await send(rust.url, endpoint, { headers });
      assert.equal(response.status, 200, await response.clone().text());
      assert.equal(response.headers.get('cache-control'), 'no-store');
      const answer = await response.json();
      assert.equal(answer.range.tz, 'America/New_York');
      assert(
        answer.accounts.every(
          (account: { status: string; windows: unknown[]; sampledAt: unknown }) =>
            account.status === 'unavailable' &&
            account.windows.length === 0 &&
            account.sampledAt === null
        )
      );
      assert.equal(answer.activity.accountAttribution, 'unavailable');
      const head = await send(rust.url, endpoint, { method: 'HEAD', headers });
      assert.equal(head.status, 200);
      assert.equal(head.headers.get('cache-control'), 'no-store');
      assert.match(head.headers.get('etag') ?? '', /^W\//);
      assert.equal(await head.text(), '');
      const custom = await send(
        rust.url,
        '/api/accounts/analytics?range=custom&from=2000-01-01&to=2000-01-02',
        { headers }
      );
      assert.equal(custom.status, 400);
      assert.equal((await custom.json()).code, 'invalid_range');
      const longer = await send(rust.url, '/api/accounts/analytics?range=90d', { headers });
      assert.equal(longer.status, 200, await longer.clone().text());
      assert.equal((await longer.json()).range.preset, '90d');
      console.log('Native Analytics composed reads with the owner-host switch off: 4/4.');
    }
    let windowsPreflightReason: string | undefined;
    // Recording runs on native Windows only, where the retired TypeScript sign-in preflight
    // answered preflight_failed (Antigravity sign-in runs on Ubuntu).
    if (registryOutput !== undefined) windowsPreflightReason = 'preflight_failed';
    for (const [index, route] of selectedRoutes) {
      const name = route.method + ' ' + route.path;
      const ownsReset = nativeReset(route.method, route.path);
      const ownsLifecycle = mode !== 'fixture' && groups.lifecycle.test(name);
      for (const role of route.roles) {
        const fixture = String(index).padStart(3, '0') + '-' + role + '.json';
        const recordRegistryRow =
          windowsPreflightReason !== undefined &&
          name === 'GET /api/accounts/registry' &&
          (role === 'session' || role === 'bar');
        const mine =
          (mode !== 'fixture' &&
            (nativeStoreHomeRow(route.method, route.path) ||
              nativeGroupRow(route.method, route.path))) ||
          (mode === 'fixture' &&
            environment.AAC_RUST_CUT_NATIVE_ROUTES === 'on' &&
            nativeGroupRow(route.method, route.path));
        const nativeContract = mine ? overrides['native/contract/' + fixture] : undefined;
        const nativeRoute = nativeContract === undefined ? undefined : route.path;
        const contract: Contract =
          (ownsLifecycle ? lifecycleOverrides['contract/' + fixture] : undefined) ??
          nativeContract ??
          (composedGolden || ownsReset ? overrides['contract/' + fixture] : undefined) ??
          JSON.parse(await fs.readFile(path.join(spec, 'contract', fixture), 'utf8'));
        const { request } = contract;
        const expected = recordRegistryRow ? structuredClone(contract.response) : contract.response;
        const expectedBody = nativeRoute
          ? normalize(expected.body, '', nativeRoute)
          : expected.body;
        if (recordRegistryRow) {
          const registry = expected.body as {
            providers: { id: string; signIn: { unavailableReason: string } }[];
          };
          const antigravity = registry.providers.find((provider) => provider.id === 'antigravity');
          assert(antigravity, 'the registry fixture has an Antigravity row');
          assert.equal(antigravity.signIn.unavailableReason, 'tool_missing');
          antigravity.signIn.unavailableReason = windowsPreflightReason!;
        }
        const headers = await roleHeaders(rust.url, role);
        let status: number;
        let body: unknown;
        let selected: Record<string, string> | undefined;
        let served = request.path;
        if (request.method === 'UPGRADE') {
          status = await upgrade(rust.url, headers);
        } else {
          let endpoint = request.path
            .replace('/{*splat}', '/')
            .replace(/:[A-Za-z]+/g, 'fixture-missing');
          if (endpoint.includes('/@regex')) endpoint = '/api/status/files/fixture/missing.txt';
          served = endpoint;
          // The route inventory stores the pattern; capture supplies this query explicitly.
          if (/accounts\/(dashboard|analytics)$/.test(endpoint)) endpoint += '?fixture=invalid';
          const requestOptions = {
            method: request.method === 'ALL' ? 'POST' : request.method,
            headers,
            body: request.body === undefined ? undefined : JSON.stringify(request.body),
          };
          let response = await send(rust.url, endpoint, requestOptions);
          // The recorded Nas1 bar row contains the first completed machine and pin sample.
          // Wait for that generation and then compare the entire response as usual.
          const pinned = (expectedBody as { pinned?: { machineProblems?: unknown[] } } | null)
            ?.pinned;
          if (nativeRoute === '/api/status' && pinned?.machineProblems && response.status === 200) {
            const deadline = Date.now() + 6000;
            while (
              (await response.clone().json()).pinned?.unavailable ===
                'the pinned threads have not been read yet' &&
              Date.now() < deadline
            ) {
              await response.arrayBuffer();
              await new Promise((resolve) => setTimeout(resolve, 100));
              response = await send(rust.url, endpoint, requestOptions);
              if (response.status !== 200) break;
            }
          }
          status = response.status;
          const text = await response.text();
          try {
            body = JSON.parse(text);
          } catch {
            body = text;
          }
          if (status === 503 && (body as { code?: string } | null)?.code === 'route_unavailable') {
            counts.decline++;
            if (recording && mine) nativeRecordingDeclines++;
            if (owns(route.path)) owned.failed++;
            if (ownsReset) resets.failed++;
            declined.add(name);
            continue;
          }
          selected = Object.fromEntries(
            expectedHeaders.flatMap((key) => {
              const value = response.headers.get(key);
              return value === null ? [] : [[key, value]];
            })
          );
          if (recording && mine) {
            recordedNative['contract/' + fixture] = {
              request: {
                method: request.method === 'ALL' ? 'POST' : request.method,
                path: served,
                role,
                ...(request.body === undefined ? {} : { body: request.body }),
              },
              response: {
                status,
                headers: normalize(selected),
                body: normalize(body, '', route.path),
              },
            } as Contract;
            counts.match++;
            continue;
          }
          const proof = selected['x-ccs-bar-token'];
          if (proof) {
            const token = (await fs.readFile(path.join(root, 'bar', '.auth-token'), 'utf8')).trim();
            assert.equal(proof, createHmac('sha256', token).update(nonce).digest('hex'));
          }
        }
        const actual =
          request.method === 'UPGRADE'
            ? { status }
            : { status, headers: normalize(selected), body: normalize(body, '', nativeRoute) };
        try {
          assert.deepEqual(actual, nativeRoute ? { ...expected, body: expectedBody } : expected);
          if (recordRegistryRow)
            registryRecords['contract/' + fixture] = {
              request,
              response: actual as Contract['response'],
            };
          counts.match++;
          if (owns(route.path)) owned.match++;
          if (ownsReset) resets.match++;
        } catch {
          const fields = [
            status !== expected.status ? `status ${status}/${expected.status}` : '',
            isDeepStrictEqual(normalize(body, '', nativeRoute), expectedBody) ? '' : 'body',
            ...expectedHeaders.filter(
              (key) =>
                normalize(selected?.[key], key) !== expected.headers?.[key] &&
                (selected?.[key] !== undefined || expected.headers?.[key] !== undefined)
            ),
          ].filter(Boolean);
          different.push(name + ' [' + role + '] ' + fields.join(', '));
          differing.set(name + ' [' + role + ']', fields);
          if (process.argv.includes('--show-fixture-diff') && fields.includes('body')) {
            console.log(
              'M0 fixture body ' +
                fixture +
                ' ' +
                JSON.stringify({
                  actual: normalize(body, '', nativeRoute),
                  expected: expectedBody,
                })
            );
          }
          counts.different++;
          if (owns(route.path)) owned.failed++;
          if (ownsReset) resets.failed++;
        }
      }
      // Capture clears the in-memory limiter before each case. Its malformed login cases
      // spend the 5-attempt budget, so restart here with the same persisted fixture state.
      if (name === 'POST /api/auth/login') {
        await rust.stop();
        rust = await boot();
      }
    }
  } finally {
    if (process.env.AAC_M6_SHOW_AUDIT === '1' && rust.audit.length)
      console.log('listener stderr:\n' + rust.audit.join(''));
    await rust.stop();
  }
} finally {
  await fs.rm(root, { recursive: true, force: true });
}
if (recording) {
  const expected = selectedRoutes.reduce(
    (total, [, route]) =>
      total +
      (nativeGroupRow(route.method, route.path) || nativeStoreHomeRow(route.method, route.path)
        ? route.roles.length
        : 0),
    0
  );
  assert(expected > 0, 'select a group with native recorder rows');
  assert.equal(
    Object.keys(recordedNative).length + nativeRecordingDeclines,
    expected,
    'account for every selected native row'
  );
  if (recordNative !== undefined) {
    const output = path.resolve(spec, recordNative);
    await fs.writeFile(output, JSON.stringify(recordedNative, null, 2) + '\n');
    console.log(
      `Recorded ${Object.keys(recordedNative).length} native rows, ${nativeRecordingDeclines} explicit declines, into ${output}`
    );
  }
  if (checkRecording !== undefined) {
    // A recording run used to report success for whatever it recorded: the file it wrote was compared with
    // nothing. --check-recording records the same rows without writing and holds them against the file the
    // reviewer is asked to trust, printing both hashes and every drifting row.
    const checked = path.resolve(spec, checkRecording);
    const committed = JSON.parse(await fs.readFile(checked, 'utf8')) as Record<string, Contract>;
    const digest = (rows: Record<string, Contract>) =>
      createHash('sha256').update(JSON.stringify(rows)).digest('hex');
    const rowHash = (row: Contract | undefined) =>
      row === undefined
        ? 'absent'
        : createHash('sha256').update(JSON.stringify(row)).digest('hex').slice(0, 12);
    const names = [...new Set([...Object.keys(recordedNative), ...Object.keys(committed)])].sort();
    const drift = names.filter((name) => !isDeepStrictEqual(recordedNative[name], committed[name]));
    console.log(
      `Recording check: ${Object.keys(recordedNative).length} recorded rows hash ${digest(recordedNative)}, ` +
        `${Object.keys(committed).length} rows hash ${digest(committed)} in ${checked}.`
    );
    if (drift.length)
      console.log(
        'Recording drift:\n' +
          drift
            .map((name) => `  ${name}: recorded ${rowHash(recordedNative[name])}, committed ${rowHash(committed[name])}`)
            .join('\n')
      );
    assert.equal(drift.length, 0, `the recording matches ${checked}`);
  }
}
console.log(
  `Rust public M0: ${counts.match} matching replies, ${counts.decline} explicit declines across ${declined.size} routes, ${counts.different} differences.`
);
console.log(`M6-owned M0 rows: ${owned.match} matched, ${owned.failed} failed.`);
if (mode !== 'fixture')
  console.log(`Rust reset M0 rows: ${resets.match} matched, ${resets.failed} failed.`);
if (group !== undefined)
  console.log(`M0 worker-removal group ${group}: ${selectedRoutes.length} routes.`);
console.log('M0 declines: ' + [...declined].join(', '));
if (different.length) console.log('M0 differences:\n' + different.join('\n'));
assert.equal(owned.failed, 0, 'M6-owned M0 contract');
assert.equal(resets.failed, 0, 'Rust reset M0 contract');
// A replayed answer that differs from its recorded contract is drift, and the console line above only
// names it: the full replay could report differences and still pass. The difference set is compared
// with `m6-known-differences.json` in both directions — a new difference fails, and a repaired one
// fails until its row is deleted — so the list of stale fixtures can only shrink. Rows outside the
// selected route set do not count as repaired: a route-group replay never sees them. A recording run
// reports what it captured instead, and a refused route still waits for --require-complete below.
if (mode !== 'fixture' && !recording) {
  const register = JSON.parse(
    await fs.readFile(path.join(spec, 'm6-known-differences.json'), 'utf8')
  ) as { differences: { key: string; why: string }[] };
  const known = new Set(register.differences.map((entry) => entry.key));
  const selectedKeys = new Set(
    selectedRoutes.flatMap(([, route]) =>
      route.roles.map((role) => `${route.method} ${route.path} [${role}]`)
    )
  );
  const fresh = [...differing.keys()].filter((key) => !known.has(key)).sort();
  const repaired = [...known]
    .filter((key) => selectedKeys.has(key) && !differing.has(key))
    .sort();
  assert.deepEqual(
    { fresh, repaired },
    { fresh: [], repaired: [] },
    'Rust M0 differences must match tests/spec/m6-known-differences.json'
  );
}
if (
  !recording &&
  (mode === 'cut-rust-only' || group !== undefined || process.argv.includes('--require-complete'))
)
  assert.equal(counts.decline + counts.different, 0, 'Rust M0 cutover gate');
if (registryOutput !== undefined) {
  assert.equal(Object.keys(registryRecords).length, 2, 'record both registry roles');
  await fs.writeFile(registryOutput, JSON.stringify(registryRecords, null, 2) + '\n', {
    flag: 'wx',
  });
}
