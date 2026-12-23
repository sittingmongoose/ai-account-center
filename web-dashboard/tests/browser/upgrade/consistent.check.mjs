import fs from 'node:fs';
import path from 'node:path';
import { createHash } from 'node:crypto';
import { untilInPage } from '../until-in-page.mjs';
import { checkRenderedHome, offlineSignIn, renderedHome } from './home-checks.mjs';
import { harnessRequest } from './harness-request.mjs';
import { handsOverByItself, handsOverOnReload } from './reload.check.mjs';

const RECOVERY_ACCOUNT = 'claude.recovery@example.invalid';

const readBuild = (dir) => {
  const manifest = JSON.parse(fs.readFileSync(path.join(dir, 'ui-build-manifest.json'), 'utf8'));
  const sha = createHash('sha256').update(fs.readFileSync(path.join(dir, manifest.wasm.path))).digest('hex');
  if (sha !== manifest.wasm.sha256) throw new Error('Retained wasm does not match its build record.');
  return manifest;
};

const frame = (page, ms = 15000) =>
  page.waitForFunction(() => window.__aacFrame === true && !!document.querySelector('.shell,.signin-page'), null, {
    timeout: ms,
  });

const state = (page) =>
  page.evaluate(async (account) => ({
    frame: window.__aacFrame === true,
    path: location.pathname + location.search + location.hash,
    text: document.body.innerText.slice(0, 220),
    usableHome:
      !!document.querySelector('.home') &&
      document.querySelector('.home').innerText.includes(account) &&
      !/view version/.test(document.body.innerText),
    splash: !!document.getElementById('aac-boot') || !!document.querySelector('.boot-splash'),
    names: await caches.keys(),
  }), RECOVERY_ACCOUNT);

async function start(t, version, { homeFixture = false } = {}) {
  await t.newContext({ viewport: { width: 1280, height: 900 }, serviceWorkers: 'allow' });
  await t.goto('/__upgrade/ready');
  await t.app.signIn();
  const { builds } = await t.app.control({ uiVersion: version, oldWorker: false, delayClassicMs: 0, failPath: null, homeFixture });
  await t.page.evaluate(async () => {
    await navigator.serviceWorker.register('/sw.js');
    await navigator.serviceWorker.ready;
  });
  await t.page.waitForFunction(() => !!navigator.serviceWorker.controller);
  await t.goto('/');
  await frame(t.page);
  await t.page.waitForTimeout(6000);
  return { origin: new URL(t.page.url()).origin, builds };
}

async function outcome(page) {
  return page.evaluate(async () => {
    const reg = await navigator.serviceWorker.getRegistration('/');
    const found = new Promise((resolve) => reg.addEventListener('updatefound', () => resolve(reg.installing), { once: true }));
    await reg.update().catch(() => {});
    const worker = await Promise.race([found, new Promise((resolve) => setTimeout(() => resolve(null), 12000))]);
    if (!worker) return 'no update';
    if (['installed', 'redundant', 'activated'].includes(worker.state)) return worker.state;
    return new Promise((resolve) => {
      worker.addEventListener('statechange', () => ['installed', 'redundant', 'activated'].includes(worker.state) && resolve(worker.state));
      setTimeout(() => resolve(worker.state), 45000);
    });
  });
}

async function launch(t, origin, address, waitFor = frame) {
  await t.page.goto(new URL(address, origin).href, { waitUntil: 'commit' });
  const ready = await waitFor(t.page, 10000).then(() => true, () => false);
  return { ...await state(t.page), ready };
}

function offline(t, origin, address, waitFor) {
  return t.app.offline(() => launch(t, origin, address, waitFor));
}

async function active(t, id) {
  for (let i = 0; i < 600; i++) {
    for (const worker of t.context.serviceWorkers()) {
      try {
        const value = await worker.evaluate(async () => ({
          id: BUILD_ID,
          state: self.registration.active?.state,
          waiting: !!self.registration.waiting,
          installing: !!self.registration.installing,
          names: await caches.keys(),
        }));
        if (value.id === id && value.state === 'activated' && !value.waiting && !value.installing) return value;
      } catch {
      }
    }
    await t.page.waitForTimeout(100);
  }
  return null;
}

export const tests = {};
const historical = new Map();

tests['native Home returns a JSON null view when its context is missing'] = async (t) => {
  await t.newContext({ viewport: { width: 1280, height: 900 }, serviceWorkers: 'block' });
  await t.goto('/__upgrade/ready');
  await t.app.signIn();
  await t.app.control({ uiVersion: 'current', oldWorker: false, delayClassicMs: 0, failPath: null, homeFixture: true });
  const base = t.run.baseURL;
  const cookie = (await t.page.context().cookies(base)).map(({ name, value }) => `${name}=${value}`).join('; ');
  const read = async (target, { auth = true, context } = {}) => {
    const headers = auth ? { cookie } : {};
    if (context !== undefined) headers['x-aac-home-context'] = context;
    const reply = await harnessRequest(base, target, { headers });
    let body;
    try {
      body = JSON.parse(reply.bytes.toString('utf8'));
    } catch {
      body = null;
    }
    const object = body !== null && typeof body === 'object' && !Array.isArray(body);
    return {
      status: reply.status,
      explicitNullView: object && Object.hasOwn(body, 'view') && body.view === null,
      declined: Boolean(object && body.decline),
      synthetic: JSON.stringify(body).includes(RECOVERY_ACCOUNT),
    };
  };
  try {
    const home = '/api/views/home?platform=mac&refresh=false';
    const unauthenticatedHome = await read(home, { auth: false });
    const unauthenticatedDashboard = await read('/api/accounts/dashboard', { auth: false });
    const badPlatform = await read('/api/views/home?platform=bogus&refresh=false');
    const missingContext = await read(home);
    const badContext = await read(home, { context: 'not-json' });
    await t.equal('the real Home route requires sign-in', unauthenticatedHome.status, 401);
    await t.equal('the real dashboard route requires sign-in', unauthenticatedDashboard.status, 401);
    await t.equal('the real Home route rejects a bad platform', badPlatform.status, 400);
    await t.check('missing context returns a JSON null view', missingContext.status === 200 && missingContext.explicitNullView, JSON.stringify(missingContext));
    await t.check('malformed context returns a declined null view', badContext.status === 200 && badContext.explicitNullView && badContext.declined, JSON.stringify(badContext));
    await t.check('the enabled fixture leaves all declined reads free of synthetic data',
      [unauthenticatedHome, unauthenticatedDashboard, badPlatform, missingContext, badContext].every((reply) => !reply.synthetic));
  } finally {
    await t.app.control({ homeFixture: false });
  }
};


function historicalTest(name, setting, run) {
  historical.set(name, { setting, run });
  tests[name] = run;
}

export function configureHistoricalTests(args, reportSkip) {
  for (const [name, { setting, run }] of historical) {
    if (args[setting]) {
      tests[name] = run;
    } else {
      delete tests[name];
      reportSkip(name, setting);
    }
  }
}
for (const [version, setting] of [
  ['previous', 'previousUi'],
  ['fix1', 'fix1Ui'],
]) {
  historicalTest(`cross-version ${version}: failed update, navigation, close last client, offline launch`, setting, async (t) => {
    const previous = readBuild(String(t.args[setting]));
    try {
      const { origin, builds } = await start(t, version, { homeFixture: true });
      await t.check('two genuinely different packaged runtimes', previous.buildId !== builds.current.buildId);
      await t.check('the older shell shows offline Sign in before update', (await offline(t, origin, '/', offlineSignIn)).ready);
      await t.goto('/__upgrade/ready');
      await t.app.control({ uiVersion: 'current', failPath: '/' + builds.current.wasmPath });
      await t.equal('interrupted replacement cannot install', await outcome(t.page), 'redundant');
      await t.page.goto(origin + '/?e2e#kept', { waitUntil: 'commit' });
      await checkRenderedHome(t, 'entry page recovers a rendered Home online');
      const online = await state(t.page);
      await t.check('retained controllers render the fixture account online', online.usableHome, JSON.stringify(online));
      await t.equal('recovery preserves destination, query and fragment', online.path, '/app/home?e2e#kept');
      await t.equal('the recovered app is not left under the loading splash', online.splash, false);
      await t.app.leavePage(() => t.page.goto('about:blank'));
      const after = await offline(t, origin, '/?e2e#kept', offlineSignIn);
      await t.check('next offline launch shows the retained shell Sign in page', after.ready, JSON.stringify(after));
      await t.equal('the offline retained app is not left under the loading splash', after.splash, false);
      await t.equal('only the retained cache survives the failed install', JSON.stringify(after.names), JSON.stringify(['aac-shell-' + previous.shellBuildId]));
      await t.shot('retained-' + version, 'Offline retained app after interrupted cross-version navigation. Synthetic data only.');
      await t.noConsoleErrors('only the deliberately interrupted wasm request may fail', {
        allow: [/Failed to load resource:.*(?:status of 503|ERR_FAILED).*\/aac_web_bg\.wasm/],
      });
      await t.app.cancelledReads(t);
    } finally {
      await t.app.control({ homeFixture: false });
    }
  });
}

historicalTest('a fixed worker preserves its complete version across a different real build', 'fix1Ui', async (t) => {
  const replacement = readBuild(String(t.args.fix1Ui));
  const { origin, builds } = await start(t, 'current');
  const cacheName = 'aac-shell-' + builds.current.shellBuildId;
  const entry = await t.page.evaluate(async (name) => (await (await caches.open(name)).match('/')).text(), cacheName);
  await t.goto('/__upgrade/ready');
  await t.app.control({ uiVersion: 'fix1', failPath: '/' + replacement.wasm.path });
  await t.equal('different runtime fails installation', await outcome(t.page), 'redundant');
  await t.page.goto(origin + '/', { waitUntil: 'commit' });
  await checkRenderedHome(t, 'ordinary navigation renders Home from the installed build');
  const saved = await t.page.evaluate(async (name) => (await (await caches.open(name)).match('/')).text(), cacheName);
  await t.equal('ordinary navigation never overwrites the installed entry', saved, entry);
  await t.app.leavePage(() => t.page.goto('about:blank'));
  await t.check('the fixed worker still shows offline Sign in', (await offline(t, origin, '/', offlineSignIn)).ready);
  await t.noConsoleErrors('only the deliberately interrupted wasm request may fail', {
    allow: [/Failed to load resource:.*(?:status of 503|ERR_FAILED).*\/aac_web_bg\.wasm/],
  });
  await t.app.cancelledReads(t);
});

historicalTest('two tabs keep replacement waiting; canonical trailing slash aliases work offline', 'fix1Ui', async (t) => {
  const { origin, builds } = await start(t, 'fix1');
  await t.goto('/__upgrade/ready');
  const second = await t.context.newPage();
  t.run.watch(second);
  try {
    await second.goto(origin + '/__upgrade/ready');
    await t.app.control({ uiVersion: 'current', failPath: null });
    await t.equal('complete replacement waits', await outcome(t.page), 'installed');
    await t.app.leavePage(() => t.page.goto('about:blank'));
    const waiting = await second.evaluate(async () => (await navigator.serviceWorker.getRegistration('/'))?.waiting?.state);
    await t.equal('remaining tab keeps replacement waiting', waiting, 'installed');
  } finally {
    await t.app.leavePage(() => second.close(), second);
  }
  const next = await active(t, builds.current.shellBuildId);
  await t.check('last client closing activates replacement', !!next, JSON.stringify(next));
  await t.equal('only the complete new cache remains', JSON.stringify(next?.names), JSON.stringify(['aac-shell-' + builds.current.shellBuildId]));
  const unknown = await t.app.offline(async () => {
    for (const tab of ['home', 'analytics', 'accounts', 'status', 'scoreboard']) {
      const address = '/app/' + tab + '/?e2e';
      await t.check('offline Sign in at alias ' + address, (await launch(t, origin, address, offlineSignIn)).ready);
    }
    return launch(t, origin, '/app/x');
  });
  await t.check('unknown app path still refuses shell fallback', !unknown.frame && unknown.text.includes('has not been downloaded'), JSON.stringify(unknown));
  const refusedUrl = new URL('/app/x', origin).href;
  const refused = t.run.events.failedRequests
    .slice(t.requestStart)
    .filter((r) => r.url === refusedUrl);
  const expectedRefusal = refused.length === 1 && refused[0].status === 503;
  await t.check('the unknown route was refused with exactly the 503', expectedRefusal, JSON.stringify(refused));
  await t.noConsoleErrors('only the explicitly refused unknown route may return 503', {
    allow: [/status of 503.*\/app\/x(?:\s|$)/],
  });
  await t.app.cancelledReads(t, 'requests: only the refused route and reads the test cancelled', {
    allow: expectedRefusal ? refused : [],
  });
});

for (const [way, handsOver] of [
  ['on Reload', handsOverOnReload],
  ['by itself on return', handsOverByItself],
]) {
  historicalTest(`a release taken back: the newer app with a saved scene hands over to the earlier one once, ${way}`, 'fix1Ui', async (t) => {
    const earlier = readBuild(String(t.args.fix1Ui));
    const keepsScene = earlier.files.some((file) => file.path.endsWith('/hologram.mjs'));
    try {
      await handsOver(t, 'current', 'fix1', { homeFixture: true, scene: true, keepsScene });
    } finally {
      await t.app.control({ homeFixture: false });
    }
  });
}

async function activateWaiting(page) {
  return page.evaluate(async () => {
    const workers = navigator.serviceWorker;
    const waiting = (await workers.getRegistration('/'))?.waiting;
    if (!waiting) return false;

    return new Promise((resolve, reject) => {
      function finish() {
        clearTimeout(deadline);
        workers.removeEventListener('controllerchange', finish);
        resolve(workers.controller === waiting);
      }
      const deadline = setTimeout(() => {
        workers.removeEventListener('controllerchange', finish);
        reject(new Error('The waiting worker did not claim the page.'));
      }, 15000);
      workers.addEventListener('controllerchange', finish);
      waiting.postMessage({ type: 'activate-now' });
    });
  });
}

tests['a replacement script missing its MIME leaves Home usable after repair and reload'] = async (t) => {
  const older = t.args.fix1Ui ? 'fix1' : 'older';
  const { origin, builds } = await start(t, older);
  const retained = 'aac-shell-' + builds[older].shellBuildId;
  const replacement = 'aac-shell-' + builds.current.shellBuildId;
  const script = '/pkg/' + builds.current.buildId + '/aac_web.js';
  const home = '/app/home?e2e';
  await t.check('installed worker controls Home and has a complete older cache', !!(await active(t, builds[older].shellBuildId)) &&
    (await state(t.page)).names.includes(retained), retained, { hard: true });
  await t.goto('/__upgrade/ready');

  await t.app.control({ uiVersion: 'current', omitContentTypePath: script });
  let faultyBytes;
  try {
    const fault = await harnessRequest(origin, script);
    faultyBytes = fault.bytes;
    await t.check('proxy serves the whole script with HTTP 200 and no content type',
      fault.status === 200 && faultyBytes.length > 0 && fault.headers['content-type'] === undefined, script, { hard: true });
    await t.equal('the MIME fault rejects the replacement install', await outcome(t.page), 'redundant');
  } finally {
    await t.app.control({ omitContentTypePath: null });
  }

  const repaired = await harnessRequest(origin, script);
  const repairedBytes = repaired.bytes;
  await t.check('origin repair restores JavaScript MIME without changing the script',
    repaired.status === 200 && /^(?:text|application)\/javascript(?:;|$)/i.test(repaired.headers['content-type'] ?? '') &&
    faultyBytes.equals(repairedBytes), script, { hard: true });

  const wronglyWaiting = await activateWaiting(t.page);
  if (wronglyWaiting) {
    await untilInPage(t, 'the faulty replacement drops the old cache it replaced', async (name) => {
      const names = await caches.keys();
      return { met: !names.includes(name), names, replaced: name };
    }, retained, { timeout: 15000, hard: true });
  }
  await t.equal('no faulty replacement can be activated', wronglyWaiting, false);

  const retainedOffline = await t.app.offline(async () => {
    const shown = await launch(t, origin, home, offlineSignIn);
    await t.equal('the Home predicate rejects offline Sign in', await t.page.evaluate(renderedHome, home), false);
    await t.app.leavePage(() => t.page.goto('about:blank'));
    return shown;
  });
  await t.check('the retained shell shows offline Sign in at the Home URL',
    retainedOffline.ready && retainedOffline.path === home, JSON.stringify(retainedOffline));
  await t.equal('the old complete cache survived', JSON.stringify(retainedOffline.names), JSON.stringify([retained]));

  await t.goto('/__upgrade/ready');
  if (!wronglyWaiting) {
    await t.equal('the repaired replacement now installs', await outcome(t.page), 'installed');
    await t.equal('the repaired worker takes control after activation', await activateWaiting(t.page), true);
  }
  await t.page.goto(origin + home, { waitUntil: 'commit' });
  await frame(t.page, 5000).catch(() => {});
  await t.page.reload({ waitUntil: 'commit' });
  await checkRenderedHome(t, 'Home renders its account view after activation and reload', { address: home });
  const reloaded = await state(t.page);
  await t.equal('only the repaired cache remains after activation', JSON.stringify(reloaded.names), JSON.stringify([replacement]));
  await t.app.cancelledReads(t);
};

tests['a served Home refusal after reload fails the rendered Home check'] = async (t) => {
  await t.newContext({ viewport: { width: 1280, height: 900 }, serviceWorkers: 'block' });
  await t.goto('/__upgrade/ready');
  await t.app.signIn();
  await t.app.control({ uiVersion: 'current', oldWorker: false, delayClassicMs: 0, failPath: null, homeFixture: false });
  const home = '/app/home?e2e';
  await t.goto(home);
  await checkRenderedHome(t, 'Home renders before the refusal', { address: home, hard: true });

  const homeRead = (url) => url.pathname === '/api/views/home';
  const refusal = "Home needs the server's account view, and this server does not offer it. Reload the app.";
  const refuseHome = async (route) => {
    const response = await route.fetch();
    const answer = await response.json();
    await route.fulfill({ response, json: { ...answer, view: null, decline: refusal } });
  };
  await t.page.route(homeRead, refuseHome);
  await t.page.reload({ waitUntil: 'commit' });
  const visibleRefusal = t.page.locator('.shell .route:not([hidden]) .home .hstate.w-crit');
  await visibleRefusal.waitFor({ state: 'visible', timeout: 15000 });
  await t.equal('the displayed refusal is the one returned by Home', (await visibleRefusal.innerText()).trim(), refusal);
  await t.equal('the Home predicate rejects the visible refusal', await t.page.evaluate(renderedHome, home), false);

  await t.page.unroute(homeRead, refuseHome);
  await t.page.reload({ waitUntil: 'commit' });
  await checkRenderedHome(t, 'Home renders when the server supplies its view again', { address: home });
};
