import { spawn } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import path from 'node:path';
import { Transform } from 'node:stream';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { homeSubstitutes } from './home-recovery.mjs';
import { stampPriorRenderer } from './renderer-fixture.mjs';
import { readLivePages } from './live-pages.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const port = Number(process.argv[2]);
const repo = path.resolve(process.argv[3]);
const runTempDir = path.resolve(process.argv[4]);

if (!Number.isInteger(port) || port <= 0) throw new Error(`Invalid listen port: ${process.argv[2]}`);

const ext = process.platform === 'win32' ? '.exe' : '';
const cliBin = path.join(repo, 'dist', 'native', `ai-account-center${ext}`);
const httpBin = path.join(repo, 'dist', 'native', `aac-http${ext}`);
const uiDir = process.env.AAC_UPGRADE_UI_DIR
  ? path.resolve(process.env.AAC_UPGRADE_UI_DIR)
  : path.join(repo, 'dist', 'ui');
const liveUiDir = process.env.AAC_UPGRADE_LIVE_UI
  ? path.resolve(process.env.AAC_UPGRADE_LIVE_UI)
  : '';
const OLD = path.join(__dirname, 'fixtures', 'previous');
const OLD_STAMP = 'f52e1a7c6000';

for (const [label, target] of [
  ['native dashboard binary', cliBin],
  ['native aac-http binary', httpBin],
  ['built Leptos frame', path.join(uiDir, 'app', 'index.html')],
  ['UI build manifest', path.join(uiDir, 'ui-build-manifest.json')],
]) {
  if (!fs.existsSync(target)) {
    throw new Error(`Missing ${label} at ${target}. Run \`bun run build\` on a Rust build host first.`);
  }
}

const flipHex = (id) => id.replace(/[0-9a-f]/g, (c) => ((parseInt(c, 16) + 8) % 16).toString(16));

function readManifest(dir) {
  return JSON.parse(fs.readFileSync(path.join(dir, 'ui-build-manifest.json'), 'utf8'));
}

function copyUncompressedUi(sourceUiDir, destDir) {
  fs.rmSync(destDir, { recursive: true, force: true });
  fs.cpSync(sourceUiDir, destDir, {
    recursive: true,
    dereference: true,
    filter: (source) => !/\.(br|gz)$/.test(source),
  });
}

function buildOlderUi(sourceUiDir, destDir) {
  const manifest = readManifest(sourceUiDir);
  const pkg = manifest.buildId;
  const stamp = manifest.shellBuildId;
  const ids = { pkg: flipHex(pkg), stamp: flipHex(stamp) };
  copyUncompressedUi(sourceUiDir, destDir);
  fs.renameSync(path.join(destDir, 'pkg', pkg), path.join(destDir, 'pkg', ids.pkg));
  const rewrite = (dir) => {
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      const file = path.join(dir, entry.name);
      if (entry.isDirectory()) rewrite(file);
      else if (/\.(html|js|mjs|json)$/.test(entry.name)) {
        const text = fs.readFileSync(file, 'utf8');
        let next = text.replaceAll(`pkg/${pkg}/`, `pkg/${ids.pkg}/`).replaceAll(`pkg/${pkg}`, `pkg/${ids.pkg}`);
        if (entry.name === 'sw.js' && dir === destDir) next = next.replace(`'${stamp}'`, `'${ids.stamp}'`);
        if (next !== text) fs.writeFileSync(file, next);
      }
    }
  };
  rewrite(destDir);
  const record = { ...manifest, buildId: ids.pkg, shellBuildId: ids.stamp, precompressed: [] };
  if (manifest.wasm?.path) record.wasm = { ...manifest.wasm, path: manifest.wasm.path.replace(pkg, ids.pkg) };
  fs.writeFileSync(path.join(destDir, 'ui-build-manifest.json'), `${JSON.stringify(record, null, 2)}\n`);
  return record;
}

function freePort() {
  return new Promise((resolve, reject) => {
    const probe = net.createServer();
    probe.unref();
    probe.on('error', reject);
    probe.listen(0, '127.0.0.1', () => {
      const addr = probe.address();
      const chosen = typeof addr === 'object' && addr ? addr.port : 0;
      probe.close((err) => (err ? reject(err) : resolve(chosen)));
    });
  });
}

function isolatedEnv(homeDir, extra = {}) {
  const base = { ...process.env };
  for (const key of [
    'AAC_T3_STATE_DB',
    'AAC_AGENT_PACKAGE_ROOT',
    'AAC_AGENT_CATALOG',
    'AAC_AGENT_IDENTITY_FILE',
    'AAC_AGENT_KNOWN_HOSTS_FILE',
    'AAC_RUST_COMPOSE_UPSTREAM',
    'AAC_RUST_COMPOSE_PROOF',
    'AAC_RUST_PUBLIC_LISTEN',
    'AAC_RUST_UI_DIR',
    'AAC_RUST_HUB_CACHE',
    'AAC_RUST_PUBLIC_EVENT_STDIN',
  ]) {
    delete base[key];
  }
  return {
    ...base,
    CCS_HOME: homeDir,
    CCS_DIR: path.join(homeDir, '.ccs'),
    HOME: homeDir,
    USERPROFILE: homeDir,
    APPDATA: path.join(homeDir, 'AppData', 'Roaming'),
    LOCALAPPDATA: path.join(homeDir, 'AppData', 'Local'),
    XDG_CONFIG_HOME: path.join(homeDir, '.config'),
    XDG_DATA_HOME: path.join(homeDir, '.local', 'share'),
    XDG_STATE_HOME: path.join(homeDir, '.local', 'state'),
    XDG_CACHE_HOME: path.join(homeDir, '.cache'),
    CODEX_HOME: path.join(homeDir, '.codex'),
    CLAUDE_CONFIG_DIR: path.join(homeDir, '.claude'),
    AAC_AGENT_REPORTS_DIR: path.join(homeDir, 'agent-reports'),
    AAC_PM_MAIL_REGISTRY_DIR: path.join(homeDir, 'agent-reports', 'pm-mail-registry'),
    AAC_STATUS_DOORBELL: 'off',
    AAC_AGENT_VERBS: 'off',
    AAC_AGENT_TRANSPORT: 'off',
    AAC_STORE_SHARE_BACKUP_DIR: 'off',
    AAC_CURSOR_BILLING_ENABLED: '0',
    AAC_CURSOR_API_BASE: 'http://127.0.0.1:1',
    SSH_AUTH_SOCK: '',
    ...extra,
  };
}

function healthCheck(targetPort) {
  return new Promise((resolve) => {
    const req = http.request({ host: '127.0.0.1', port: targetPort, path: '/api/health', timeout: 1000 }, (res) => {
      res.resume();
      resolve(res.statusCode === 200);
    });
    req.on('error', () => resolve(false));
    req.on('timeout', () => {
      req.destroy();
      resolve(false);
    });
    req.end();
  });
}

async function waitForHealth(name, child, targetPort, timeoutMs = 45000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (child.exitCode !== null) {
      throw new Error(`Native server "${name}" exited early with code ${child.exitCode}`);
    }
    if (await healthCheck(targetPort)) return;
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error(`Timed out waiting for native server "${name}" on 127.0.0.1:${targetPort}`);
}

const children = [];
let shuttingDown = false;

function stopChildren() {
  shuttingDown = true;
  for (const { child } of children) {
    if (child.exitCode === null) {
      try {
        child.kill('SIGTERM');
      } catch {
      }
    }
  }
}

function spawnTracked(name, command, args, env) {
  const child = spawn(command, args, { cwd: repo, env, stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true });
  const tail = [];
  const remember = (chunk) => {
    for (const line of chunk.toString('utf8').split(/\r?\n/)) {
      if (!line) continue;
      tail.push(line);
      if (tail.length > 40) tail.shift();
    }
  };
  child.stdout?.on('data', remember);
  child.stderr?.on('data', remember);
  child.on('exit', (code, signal) => {
    if (!shuttingDown) {
      console.error(`[upgrade-native] child "${name}" exited unexpectedly (code=${code}, signal=${signal})`);
      if (tail.length) console.error(tail.join('\n'));
      stopChildren();
      process.exit(1);
    }
  });
  children.push({ name, child, tail });
  return child;
}

fs.mkdirSync(runTempDir, { recursive: true });
const home = path.join(runTempDir, 'home');
const reports = path.join(home, 'agent-reports');
fs.mkdirSync(path.join(home, '.ccs'), { recursive: true });
fs.mkdirSync(path.join(reports, 'pm-mail-registry'), { recursive: true });

{
  const { writeStatusFixture } = await import(pathToFileURL(path.join(repo, 'scripts', 'status-fixture.mjs')).href);
  writeStatusFixture(reports, { ccsDir: path.join(home, '.ccs'), withKinds: true });
  const { writeScoreboardFixture } = await import(
    pathToFileURL(path.join(repo, 'scripts', 'scoreboard-fixture.mjs')).href
  );
  writeScoreboardFixture(reports);
}

const currentManifest = readManifest(uiDir);
const olderUiDir = process.env.AAC_UPGRADE_OLDER_UI
  ? path.resolve(process.env.AAC_UPGRADE_OLDER_UI)
  : path.join(runTempDir, 'older-ui');
const olderManifest = process.env.AAC_UPGRADE_OLDER_UI
  ? readManifest(olderUiDir)
  : buildOlderUi(uiDir, olderUiDir);
const liveManifest = liveUiDir ? readLivePages(liveUiDir, process.env.AAC_UPGRADE_LIVE_COMMIT).manifest : null;

const buildSummary = (dir, m) => ({
  dir,
  commit: m.commit ?? null,
  buildId: m.buildId,
  shellBuildId: m.shellBuildId,
  wasmPath: m.wasm?.path ?? `pkg/${m.buildId}/aac_web_bg.wasm`,
});

const builds = {
  current: buildSummary(uiDir, currentManifest),
  older: buildSummary(olderUiDir, olderManifest),
};
builds.second = builds.older;
if (liveUiDir) builds.live = buildSummary(liveUiDir, liveManifest);

if (currentManifest.files?.some(file => file.path.endsWith('/hologram.mjs')) &&
    fs.readFileSync(path.join(uiDir, 'app/index.html'), 'utf8').includes('data-aac-page=')) {
  const dir = path.join(runTempDir, 'prior-renderer');
  copyUncompressedUi(uiDir, dir);
  builds.priorRenderer = buildSummary(dir, stampPriorRenderer(dir));
}

const backends = {};

const mainPort = await freePort();
const mainChild = spawnTracked(
  'current (ai-account-center)',
  cliBin,
  ['dashboard', '--no-open', '--host', '127.0.0.1', '--port', String(mainPort)],
  isolatedEnv(home, { AAC_RUST_UI_DIR: uiDir })
);
backends.current = mainPort;

async function startStaticBackend(key, targetUiDir) {
  const staticPort = await freePort();
  const staticHome = path.join(runTempDir, `static-${key}`);
  fs.mkdirSync(path.join(staticHome, '.ccs'), { recursive: true });
  const child = spawnTracked(
    `${key} (aac-http --public)`,
    httpBin,
    ['--public'],
    isolatedEnv(staticHome, {
      AAC_RUST_PUBLIC_LISTEN: `127.0.0.1:${staticPort}`,
      AAC_RUST_UI_DIR: targetUiDir,
    })
  );
  backends[key] = staticPort;
  return { name: key, child, port: staticPort };
}

const started = [
  { name: 'current', child: mainChild, port: mainPort },
  await startStaticBackend('older', olderUiDir),
];
backends.second = backends.older;
if (builds.priorRenderer) started.push(await startStaticBackend('priorRenderer', builds.priorRenderer.dir));
if (liveUiDir) started.push(await startStaticBackend('live', liveUiDir));

for (const [name, envKey] of [
  ['previous', 'AAC_UPGRADE_PREVIOUS_UI'],
  ['fix1', 'AAC_UPGRADE_FIX1_UI'],
]) {
  if (process.env[envKey]) {
    const dir = path.resolve(process.env[envKey]);
    builds[name] = buildSummary(dir, readManifest(dir));
    started.push(await startStaticBackend(name, dir));
  }
}

await Promise.all(started.map(({ name, child, port: p }) => waitForHealth(name, child, p)));

const homeReads = homeSubstitutes(JSON.parse(fs.readFileSync(path.join(__dirname, 'fixtures/home-view.json'), 'utf8')));
const state = {
  oldWorker: false, uiVersion: 'current', delayClassicMs: 0, failPath: null, sceneFault: null, bytesPerSecond: 0, homeFixture: false,
  signInPage: false,
};
let delivered = [];
let lineFree = 0;
const atLineSpeed = (bytesPerSecond) => new Transform({
  transform(chunk, _encoding, done) {
    const now = performance.now();
    lineFree = Math.max(lineFree, now) + (chunk.length * 1000) / bytesPerSecond;
    setTimeout(done, lineFree - now, null, chunk);
  },
});
const isApiPath = (pathname) => /^\/(?:api|v0)(?:\/|$)|^\/ws$/i.test(pathname);

function readJsonBody(req) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    let bytes = 0;
    req.on('data', (chunk) => {
      bytes += chunk.length;
      if (bytes > 65536) {
        reject(new Error('Control request body too large.'));
        req.destroy();
        return;
      }
      chunks.push(chunk);
    });
    req.on('end', () => {
      try {
        resolve(chunks.length ? JSON.parse(Buffer.concat(chunks).toString('utf8')) : {});
      } catch (err) {
        reject(err);
      }
    });
    req.on('error', reject);
  });
}

function forwardHttp(req, res, targetPort, { stripCookie = false, omitContentType = false, record = null } = {}) {
  const headers = { ...req.headers };
  if (stripCookie) delete headers.cookie;
  const upstream = http.request(
    { host: '127.0.0.1', port: targetPort, path: req.url, method: req.method, headers },
    (upstreamRes) => {
      const responseHeaders = { ...upstreamRes.headers };
      if (omitContentType) delete responseHeaders['content-type'];
      if (!res.headersSent) res.writeHead(upstreamRes.statusCode || 502, responseHeaders);
      if (record) upstreamRes.on('data', (chunk) => { record.bytes += chunk.length; });
      (state.bytesPerSecond ? upstreamRes.pipe(atLineSpeed(state.bytesPerSecond)) : upstreamRes).pipe(res);
    }
  );
  upstream.on('error', () => {
    if (!res.headersSent) res.writeHead(502, { 'content-type': 'text/plain; charset=utf-8' });
    if (!res.writableEnded) res.end('Upstream native server unavailable.');
  });
  req.on('aborted', () => upstream.destroy());
  res.on('close', () => {
    if (!res.writableEnded) upstream.destroy();
  });
  req.pipe(upstream);
}

function forwardHomeRead(req, res, substitute) {
  const headers = { ...req.headers };
  delete headers['accept-encoding'];
  const upstream = http.request(
    { host: '127.0.0.1', port: mainPort, path: req.url, method: req.method, headers },
    (upstreamRes) => {
      const chunks = [];
      upstreamRes.on('data', (chunk) => chunks.push(chunk));
      upstreamRes.on('end', () => {
        if (res.writableEnded) return;
        const raw = Buffer.concat(chunks);
        const status = upstreamRes.statusCode || 502;
        let synthetic = null;
        if (status === 200) {
          try {
            synthetic = substitute(JSON.parse(raw.toString('utf8')));
          } catch {
            synthetic = null;
          }
        }
        if (synthetic === null) {
          res.writeHead(status, upstreamRes.headers);
          res.end(raw);
          return;
        }
        const body = Buffer.from(JSON.stringify(synthetic));
        const out = { ...upstreamRes.headers };
        delete out['content-length'];
        delete out['content-encoding'];
        delete out['transfer-encoding'];
        res.writeHead(200, {
          ...out,
          'content-type': 'application/json; charset=utf-8',
          'cache-control': 'no-store',
          'content-length': body.length,
        });
        res.end(body);
      });
      upstreamRes.on('error', () => res.destroy());
    }
  );
  upstream.on('error', () => {
    if (!res.headersSent) res.writeHead(502, { 'content-type': 'text/plain; charset=utf-8' });
    if (!res.writableEnded) res.end('Upstream native server unavailable.');
  });
  req.on('aborted', () => upstream.destroy());
  res.on('close', () => {
    if (!res.writableEnded) upstream.destroy();
  });
  req.pipe(upstream);
}

const server = http.createServer(async (req, res) => {
  let pathname = '/';
  try {
    pathname = new URL(req.url || '/', 'http://127.0.0.1').pathname;
  } catch {
    pathname = '/';
  }

  if (req.method === 'GET' && pathname === '/__upgrade/ready') {
    res.writeHead(200, { 'content-type': 'text/plain; charset=utf-8', 'cache-control': 'no-store' });
    res.end('fixture only');
    return;
  }
  if (req.method === 'GET' && pathname === '/__upgrade/other-app.js') {
    res.writeHead(200, { 'content-type': 'text/javascript; charset=utf-8', 'cache-control': 'no-store' });
    res.end('');
    return;
  }
  if (pathname === '/__upgrade/control') {
    if (req.method === 'GET') {
      res.writeHead(200, { 'content-type': 'application/json; charset=utf-8', 'cache-control': 'no-store' });
      res.end(JSON.stringify({ ...state, builds, delivered }));
      return;
    }
    if (req.method === 'POST') {
      try {
        const body = await readJsonBody(req);
        if (typeof body.oldWorker === 'boolean') state.oldWorker = body.oldWorker;
        if (body.sceneFault === null || typeof body.sceneFault?.path === 'string') state.sceneFault = body.sceneFault;
        if (typeof body.bytesPerSecond === 'number' && body.bytesPerSecond >= 0) state.bytesPerSecond = body.bytesPerSecond;
        if (typeof body.homeFixture === 'boolean') state.homeFixture = body.homeFixture;
        if (typeof body.signInPage === 'boolean') state.signInPage = body.signInPage;
        if (typeof body.uiVersion === 'string') state.uiVersion = body.uiVersion;
        if (typeof body.delayClassicMs === 'number' && Number.isFinite(body.delayClassicMs) && body.delayClassicMs >= 0) {
          state.delayClassicMs = body.delayClassicMs;
        }
        if (body.failPath === null || typeof body.failPath === 'string') state.failPath = body.failPath;
        if (body.omitContentTypePath === null || typeof body.omitContentTypePath === 'string') {
          state.omitContentTypePath = body.omitContentTypePath;
        }
        res.writeHead(200, { 'content-type': 'application/json; charset=utf-8', 'cache-control': 'no-store' });
        res.end(JSON.stringify({ ...state, builds, delivered }));
        delivered = [];
      } catch {
        res.writeHead(400, { 'content-type': 'application/json; charset=utf-8', 'cache-control': 'no-store' });
        res.end(JSON.stringify({ error: 'Invalid control payload.' }));
      }
      return;
    }
  }

  if (state.signInPage) {
    res.writeHead(200, { 'content-type': 'text/html; charset=utf-8', 'cache-control': 'no-store' });
    res.end('<!doctype html><title>Guest network</title><h1>Sign in to this network</h1>');
    return;
  }

  if (req.method === 'GET' && pathname === state.sceneFault?.path) {
    delivered.push({ path: pathname, bytes: 0, fault: state.sceneFault.kind });
    if (state.sceneFault.kind === 'silent') return;
    if (state.sceneFault.kind === 'missing') {
      res.writeHead(404, { 'content-type': 'text/plain; charset=utf-8', 'cache-control': 'no-store' });
      res.end('Not found.');
      return;
    }
    const bytes = fs.readFileSync(path.join(builds[state.uiVersion].dir, pathname)).subarray(0, -1024);
    res.writeHead(200, {
      'content-type': pathname.endsWith('.mp3') ? 'audio/mpeg' : 'text/javascript; charset=utf-8',
      'content-length': bytes.length,
      'cache-control': 'no-store',
    });
    res.end(bytes);
    return;
  }

  if (state.failPath && pathname === state.failPath) {
    res.writeHead(503, { 'content-type': 'text/plain; charset=utf-8', 'cache-control': 'no-store' });
    res.end('Fixture failure.');
    return;
  }

  if (state.oldWorker && req.method === 'GET' && pathname === '/sw.js') {
    const source = fs.readFileSync(path.join(OLD, 'sw.js'), 'utf8').replace('__AAC_BUILD_ID__', OLD_STAMP);
    res.writeHead(200, { 'content-type': 'text/javascript; charset=utf-8', 'cache-control': 'no-cache' });
    res.end(source);
    return;
  }
  if (state.oldWorker && req.method === 'GET' && pathname === '/sw-route.js') {
    const source = fs.readFileSync(path.join(OLD, 'sw-route.js'));
    res.writeHead(200, { 'content-type': 'text/javascript; charset=utf-8', 'cache-control': 'no-cache' });
    res.end(source);
    return;
  }

  if (state.homeFixture && req.method === 'GET' && homeReads.has(pathname)) {
    forwardHomeRead(req, res, homeReads.get(pathname));
    return;
  }

  if (isApiPath(pathname)) {
    forwardHttp(req, res, mainPort);
    return;
  }

  const classicRoute = !pathname.startsWith('/app') && !path.posix.basename(pathname).includes('.');
  const forwardUi = () => {
    const targetPort = backends[state.uiVersion];
    if (!targetPort) {
      res.writeHead(500, { 'content-type': 'text/plain; charset=utf-8' });
      res.end(`Unknown or unconfigured UI version: ${state.uiVersion}`);
      return;
    }
    const record = { path: pathname, bytes: 0 };
    delivered.push(record);
    forwardHttp(req, res, targetPort, {
      stripCookie: targetPort !== mainPort,
      omitContentType: req.method === 'GET' && pathname === state.omitContentTypePath,
      record,
    });
  };

  if (state.delayClassicMs > 0 && classicRoute) {
    const timer = setTimeout(forwardUi, state.delayClassicMs);
    req.on('close', () => clearTimeout(timer));
  } else {
    forwardUi();
  }
});

server.on('upgrade', (req, socket, head) => {
  const upstream = net.connect(mainPort, '127.0.0.1', () => {
    let lines = `${req.method} ${req.url} HTTP/1.1\r\n`;
    for (let i = 0; i < req.rawHeaders.length; i += 2) {
      lines += `${req.rawHeaders[i]}: ${req.rawHeaders[i + 1]}\r\n`;
    }
    lines += '\r\n';
    upstream.write(lines);
    if (head?.length) upstream.write(head);
    upstream.pipe(socket).pipe(upstream);
  });
  upstream.on('error', () => socket.destroy());
  socket.on('error', () => upstream.destroy());
});

function shutdown() {
  if (shuttingDown) return;
  shuttingDown = true;
  server.close();
  stopChildren();
  const wait = Promise.all(
    children.map(({ child }) =>
      child.exitCode !== null ? Promise.resolve() : new Promise((resolve) => child.once('exit', resolve))
    )
  );
  const timer = setTimeout(() => {
    for (const { child } of children) {
      if (child.exitCode === null) {
        try {
          child.kill('SIGKILL');
        } catch {
        }
      }
    }
    process.exit(0);
  }, 2000);
  timer.unref();
  wait.then(() => {
    clearTimeout(timer);
    process.exit(0);
  });
}

process.on('exit', stopChildren);
for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, shutdown);

server.listen(port, '127.0.0.1', () => {
  console.log(
    `native upgrade server on http://127.0.0.1:${port}/ (current=${mainPort}, older=${backends.older})`
  );
});
