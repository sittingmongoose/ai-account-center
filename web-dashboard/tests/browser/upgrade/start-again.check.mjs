import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { checkRecordedRequestFailures, recordRequestFailures } from '../request-failures.mjs';
import { untilInPage } from '../until-in-page.mjs';
import { checkRenderedHome, offlineSignIn } from './home-checks.mjs';

const PAGE = '/app/home';
const CLOCK = 62;
const LOST = {
  'the WebAssembly program': (path) => /^\/pkg\/[a-f0-9]{12}\/aac_web_bg\.wasm$/.test(path),
  'the script': (path) => /^\/pkg\/[a-f0-9]{12}\/aac_web\.js$/.test(path),
  'everything but the first document': (path) => path !== PAGE,
};
const EXPECTED = /Failed to fetch|Failed to load resource|WebAssembly|CompileError/;
const HOLDERS = { browser: ['Reload'], 'iPhone app': ['Reload', 'Change dashboard address'] };

const notice = (t) => t.page.locator('.start-message');
const button = (t, name) => t.page.getByRole('button', { name, exact: true });

async function enter(t, holder, serviceWorkers, uiVersion = 'current') {
  await t.newContext({ viewport: { width: 402, height: 874 }, isMobile: true, hasTouch: true, serviceWorkers });
  await t.page.addInitScript(({ app, clock }) => {
    document.addEventListener('DOMContentLoaded', () => document.documentElement.style.setProperty('--safe-top', `${clock}px`), { once: true });
    if (!app) return;
    window.messagesToTheApp = [];
    window.webkit = { messageHandlers: { aacHologram: { postMessage: (message) => window.messagesToTheApp.push(message) } } };
  }, { app: holder === 'iPhone app', clock: CLOCK });
  await t.goto('/__upgrade/ready');
  await t.app.signIn();
  await t.app.control({ uiVersion, oldWorker: false, delayClassicMs: 0, failPath: null, signInPage: false });
}

const disconnected = (request, event) =>
  request.method() === 'GET' && /^net::ERR_(INTERNET_DISCONNECTED|FAILED)$/.test(event.error);

async function whileTheLineIsDown(t, lost, action) {
  const refuse = (route) => route.abort('internetdisconnected');
  const matches = (url) => lost(url.pathname);
  await t.page.route(matches, refuse);
  try {
    return await recordRequestFailures(t, action, disconnected);
  } finally {
    await t.page.unroute(matches, refuse);
  }
}

async function pressReload(t) {
  await Promise.all([t.page.waitForEvent('load', { timeout: 30000 }), button(t, 'Reload').click()]);
}

export const tests = {};

for (const [holder, offered] of Object.entries(HOLDERS)) {
  for (const [part, lost] of Object.entries(LOST)) {
    tests[`${holder}: ${part} does not arrive, and the notice itself leads on`] = async (t) => {
      await enter(t, holder, 'block');
      await whileTheLineIsDown(t, lost, async () => {
        await t.goto(PAGE, { settleMs: 0 });
        await notice(t).waitFor({ state: 'visible', timeout: 15000 });
      });
      await t.check('it says what happened', (await notice(t).textContent()).startsWith('This page could not start.'));
      await t.equal('its buttons', JSON.stringify(await notice(t).getByRole('button').allTextContents()), JSON.stringify(offered));
      const boxes = await notice(t).getByRole('button').evaluateAll((all) => all.map((e) => e.getBoundingClientRect().toJSON()));
      await t.check('each is below the clock, on the glass and large enough for a finger',
        boxes.length > 0 && boxes.every((b) => b.top >= CLOCK && b.bottom <= 874 && b.left >= 0 && b.right <= 402 && b.height >= 44),
        JSON.stringify(boxes));
      if (offered.includes('Change dashboard address')) {
        await button(t, 'Change dashboard address').click();
        await t.equal('the app hears it once', JSON.stringify(await t.page.evaluate(() => window.messagesToTheApp)), '[{"action":"address"}]');
      }
      await pressReload(t);
      await checkRenderedHome(t, 'Reload starts the app once the line is back', { timeout: 20000 });
      await t.equal('and the notice is gone', await notice(t).count(), 0);
      await t.noConsoleErrors('only the lost files reached the console', { allow: [EXPECTED] });
      await checkRecordedRequestFailures(t, 'requests: only the lost files failed');
    };
  }

  tests[`${holder}: a page that starts shows neither notice nor buttons`] = async (t) => {
    await enter(t, holder, 'block');
    await t.goto(PAGE);
    await checkRenderedHome(t, 'Home is shown', { timeout: 20000 });
    await t.equal('no notice', await notice(t).count(), 0);
    for (const name of HOLDERS['iPhone app']) await t.equal(`no "${name}"`, await button(t, name).count(), 0);
  };
}

const savedCopies = (page) => page.evaluate(async () => {
  const copies = {};
  for (const name of await caches.keys()) {
    const release = /^aac-shell-([a-f0-9]{12})$/.exec(name)?.[1];
    if (!release) continue;
    const saved = await caches.open(name);
    const keys = await saved.keys();
    const program = keys.find((key) => key.url.endsWith('/aac_web_bg.wasm'));
    copies[release] = { files: keys.length, program: program ? (await (await saved.match(program)).arrayBuffer()).byteLength : 0 };
  }
  return copies;
});

const holdsWholeCopy = async ({ release, files, program }) => {
  const registration = await navigator.serviceWorker.getRegistration('/');
  if (!navigator.serviceWorker.controller || registration?.active?.state !== 'activated') return false;
  if ((await caches.keys()).filter((name) => /^aac-shell-[a-f0-9]{12}$/.test(name)).join() !== `aac-shell-${release}`) return false;
  const saved = await caches.open(`aac-shell-${release}`);
  const keys = await saved.keys();
  const kept = keys.find((key) => key.url.endsWith('/aac_web_bg.wasm'));
  return keys.length === files && !!kept && (await (await saved.match(kept)).arrayBuffer()).byteLength === program;
};

const cutTheSavedProgramShort = (page) => page.evaluate(async () => {
  for (const name of await caches.keys()) {
    if (!name.startsWith('aac-shell-')) continue;
    const saved = await caches.open(name);
    for (const key of await saved.keys()) {
      if (key.url.endsWith('/aac_web_bg.wasm')) await saved.put(key, new Response('cut short', { headers: { 'content-type': 'application/wasm' } }));
    }
  }
});

function wholeCopyOf({ dir, shellBuildId, wasmPath }) {
  const precache = /var PRECACHE = (\[[^\]]*\]);/.exec(readFileSync(join(dir, 'sw.js'), 'utf8'))[1];
  return { release: shellBuildId, files: JSON.parse(precache).length, program: readFileSync(join(dir, wasmPath)).length };
}

async function saveCopy(t, uiVersion = 'current') {
  await enter(t, 'browser', 'allow', uiVersion);
  const builds = await t.app.builds();
  await t.goto(PAGE);
  await checkRenderedHome(t, 'Home is shown', { timeout: 30000, hard: true });
  const whole = wholeCopyOf(builds[uiVersion]);
  await untilInPage(t, `the worker holds a whole copy of ${whole.files} files`, holdsWholeCopy, whole, { timeout: 45000, hard: true });
  const damaged = JSON.stringify({ [whole.release]: { files: whole.files, program: 9 } });
  return { builds, whole, damaged };
}

async function showsNotice(t) {
  await t.page.reload({ waitUntil: 'load' });
  await notice(t).waitFor({ state: 'visible', timeout: 15000 });
}

async function startsWithoutAConnection(t) {
  await t.app.leavePage(() => t.page.goto('about:blank'));
  await t.app.offline(async () => {
    await t.page.goto(new URL(PAGE, t.run.baseURL).href, { waitUntil: 'commit', timeout: 20000 });
    await offlineSignIn(t.page, 20000);
    await t.check('without a connection the saved copy starts', true);
    await t.app.leavePage(() => t.page.goto('about:blank'));
  });
}

tests['A saved copy that cannot start: Reload saves it anew, and keeps it while the server is out of reach'] = async (t) => {
  const { whole, damaged } = await saveCopy(t);
  await cutTheSavedProgramShort(t.page);
  for (const round of ['once', 'twice']) {
    await showsNotice(t);
    await t.equal(`the browser's own reload fails ${round}`, JSON.stringify(await savedCopies(t.page)), damaged);
  }
  await recordRequestFailures(t, async () => {
    await t.context.setOffline(true);
    try {
      await pressReload(t);
      await notice(t).waitFor({ state: 'visible', timeout: 15000 });
      await t.equal('without the server nothing saved is thrown away', JSON.stringify(await savedCopies(t.page)), damaged);
    } finally {
      await t.context.setOffline(false);
    }
  }, disconnected);
  await pressReload(t);
  await checkRenderedHome(t, 'with the server Reload starts the app', { timeout: 30000 });
  await untilInPage(t, 'and the worker holds a whole copy again', holdsWholeCopy, whole, { timeout: 45000 });
  await t.page.reload({ waitUntil: 'load' });
  await checkRenderedHome(t, 'the new copy starts', { timeout: 30000 });
  await startsWithoutAConnection(t);
  await t.noConsoleErrors('only the damaged copy reached the console', { allow: [EXPECTED] });
  await checkRecordedRequestFailures(t, 'requests: only those without a line failed');
};

tests['A saved copy that cannot start, with a second tab open: Reload saves the whole copy anew'] = async (t) => {
  const { whole } = await saveCopy(t);
  const second = await t.context.newPage();
  t.run.watch(second);
  try {
    await second.goto(t.page.url());
    await second.waitForFunction(() => !!navigator.serviceWorker.controller && !!document.querySelector('.shell'), null, { timeout: 30000 });
    const opened = await second.evaluate(() => performance.timeOrigin);
    await t.page.bringToFront();
    await cutTheSavedProgramShort(t.page);
    await showsNotice(t);
    await pressReload(t);
    await checkRenderedHome(t, 'Reload starts the app', { timeout: 30000 });
    await untilInPage(t, `the worker holds all ${whole.files} files again`, holdsWholeCopy, whole, { timeout: 45000 });
    await t.equal('the second tab was left alone', await second.evaluate(() => performance.timeOrigin), opened);
  } finally {
    await t.app.leavePage(() => second.close(), second);
  }
  await startsWithoutAConnection(t);
  await t.noConsoleErrors('only the damaged copy reached the console', { allow: [EXPECTED] });
  await t.app.cancelledReads();
};

tests["A saved copy that cannot start behind a network's sign-in page: Reload keeps it, and another app's worker too"] = async (t) => {
  const { whole, damaged } = await saveCopy(t);
  await t.page.evaluate(() => navigator.serviceWorker.register('/__upgrade/other-app.js', { scope: '/__upgrade/other-app/' }));
  const scopes = () => t.page.evaluate(async () =>
    (await navigator.serviceWorker.getRegistrations()).map(({ scope }) => new URL(scope).pathname).sort().join());
  await cutTheSavedProgramShort(t.page);
  await showsNotice(t);
  await t.app.control({ signInPage: true });
  try {
    await pressReload(t);
    await t.until("the network's own page is shown", () => document.title === 'Guest network', null, { timeout: 15000 });
    await t.equal('nothing saved is thrown away', JSON.stringify(await savedCopies(t.page)), damaged);
    await t.equal('both workers stay', await scopes(), '/,/__upgrade/other-app/');
  } finally {
    await t.app.control({ signInPage: false });
  }
  await t.page.reload({ waitUntil: 'load' });
  await checkRenderedHome(t, 'past the sign-in the next start runs the app', { timeout: 30000 });
  await untilInPage(t, 'and the worker saves a whole copy', holdsWholeCopy, whole, { timeout: 45000 });
  await t.equal("the other app's worker is still there", await scopes(), '/,/__upgrade/other-app/');
  await t.noConsoleErrors('only the damaged copy and the foreign answers reached the console', { allow: [EXPECTED, /MIME type|SecurityError/] });
  await t.app.cancelledReads();
};

async function showsTheNoticeOf(t, { wasmPath }) {
  await showsNotice(t);
  const program = await t.page.evaluate(() => document.querySelector('link[rel="modulepreload"]').getAttribute('href'));
  await t.equal('the page that cannot start', program, '/' + wasmPath.replace('_bg.wasm', '.js'));
}

async function cannotStartItsDamagedCopy(t, earlier) {
  await cutTheSavedProgramShort(t.page);
  await t.app.control({ uiVersion: 'current' });
  await showsTheNoticeOf(t, earlier);
}

async function cannotLoadWithoutACopy(t, earlier, current) {
  await t.page.evaluate(async (name) => {
    const saved = await caches.open(name);
    for (const key of await saved.keys()) await saved.delete(key);
  }, 'aac-shell-' + earlier.shellBuildId);
  await t.app.control({ uiVersion: 'current', failPath: '/' + current.wasmPath });
  try {
    await showsTheNoticeOf(t, current);
  } finally {
    await t.app.control({ failPath: null });
  }
}

async function launchAgain(t) {
  await untilInPage(t, 'the browser itself has installed this release', async () =>
    !!(await navigator.serviceWorker.getRegistration('/')).waiting, null, { timeout: 45000, hard: true });
  const script = new URL('/sw.js', t.run.baseURL).href;
  const installed = t.context.serviceWorkers().findLast((worker) => worker.url() === script);
  await t.app.leavePage(() => t.page.goto('about:blank'));
  await installed.evaluate(() => new Promise((takenOver) => {
    const look = () => { if (self.serviceWorker.state === 'activated') takenOver(); };
    self.serviceWorker.addEventListener('statechange', look);
    look();
  }));
  await t.goto(PAGE);
}

const older = () => 'older';
const realOrOlder = (t) => (t.args.fix1Ui ? 'fix1' : 'older');
const EARLIER_COPIES = {
  "An earlier release that cannot start its damaged copy: one press on Reload runs this release": [older, cannotStartItsDamagedCopy, pressReload],
  "An earlier release that cannot start its damaged copy: the next launch runs this release": [realOrOlder, cannotStartItsDamagedCopy, launchAgain],
  "This release's page under an earlier worker whose copy is gone: one press on Reload runs it": [realOrOlder, cannotLoadWithoutACopy, pressReload],
};

for (const [name, [release, fails, goOn]] of Object.entries(EARLIER_COPIES)) {
  tests[name] = async (t) => {
    const earlier = release(t);
    const { builds } = await saveCopy(t, earlier);
    await fails(t, builds[earlier], builds.current);
    await goOn(t);
    await checkRenderedHome(t, 'this release starts', { timeout: 30000 });
    await untilInPage(t, "this release's whole copy is all that is saved", holdsWholeCopy, wholeCopyOf(builds.current), { timeout: 45000 });
    await startsWithoutAConnection(t);
    await t.noConsoleErrors('only the missing program reached the console', { allow: [EXPECTED, /The runtime download failed\./] });
    await t.app.cancelledReads(t, 'requests: only the missing program failed', {
      allow: t.run.events.failedRequests.slice(t.requestStart).filter(({ url }) => new URL(url).pathname === '/' + builds.current.wasmPath),
    });
  };
}
