import fs from 'node:fs';
import path from 'node:path';
import { checkRenderedHome, offlineSignIn } from './home-checks.mjs';

function stampedPrecache(swSource) {
  const match = /var PRECACHE = (\[[^\]]*\]);/.exec(swSource);
  if (!match) return null;
  try {
    const list = JSON.parse(match[1]);
    return Array.isArray(list) && list.every((entry) => typeof entry === 'string') ? list : null;
  } catch {
    return null;
  }
}
const CLASSIC = fs.readFileSync(new URL('./fixtures/previous/classic-index.html', import.meta.url), 'utf8');
const OLD_CACHE = 'aac-shell-f52e1a7c6000';
const SLOW_MS = 12000;

async function previousRelease(t) {
  await t.newContext({ viewport: { width: 1280, height: 900 }, serviceWorkers: 'allow' });
  await t.goto('/__upgrade/ready');
  await t.app.signIn();
  const { builds } = await t.app.control({ uiVersion: 'current', oldWorker: true, delayClassicMs: 0, failPath: null });
  await t.page.evaluate(async () => {
    await navigator.serviceWorker.register('/sw.js');
    await navigator.serviceWorker.ready;
  });
  await t.page.waitForFunction(() => !!navigator.serviceWorker.controller, null, { timeout: 15000 });
  return builds;
}

async function cachedClassicPage(t) {
  await t.page.evaluate(
    async ({ html, name }) => {
      localStorage.setItem('aac-frame', 'classic');
      const cache = await caches.open(name);
      await cache.put('/', new Response(html, { headers: { 'Content-Type': 'text/html' } }));
      await cache.put('/bridge.js', new Response('// retired bridge\n', { headers: { 'Content-Type': 'text/javascript' } }));
    },
    { html: CLASSIC, name: OLD_CACHE }
  );
}

const frameSignedIn = (t, ms) =>
  t.page.waitForFunction(
    () => window.__aacFrame === true && !!document.querySelector('.shell') && !document.querySelector('.signin-page') && !document.querySelector('.boot-splash'),
    null,
    { timeout: ms }
  );

const runningBuild = (page) =>
  page.evaluate(
    () =>
      /\/pkg\/([a-f0-9]{12})\//.exec(document.querySelector('link[rel="modulepreload"]')?.getAttribute('href') || '')?.[1] ??
      null
  );

const installOutcome = (t) =>
  t.page.evaluate(async () => {
    const reg = await navigator.serviceWorker.getRegistration('/');
    if (!reg) return 'not registered';
    const found = new Promise((resolve) => reg.addEventListener('updatefound', () => resolve(reg.installing), { once: true }));
    let refusal = '';
    try {
      await reg.update();
    } catch (error) {
      refusal = `update() refused: ${error?.message ?? error}`;
    }
    const waitMs = 45000;
    const worker = await Promise.race([found, new Promise((resolve) => setTimeout(() => resolve(null), waitMs))]);
    if (!worker) return refusal ? `no update (${refusal})` : `no updatefound in ${waitMs / 1000} s`;
    const settled = (s) => s === 'installed' || s === 'redundant' || s === 'activated';
    if (settled(worker.state)) return worker.state;
    return new Promise((resolve) => {
      worker.addEventListener('statechange', () => settled(worker.state) && resolve(worker.state));
      setTimeout(() => resolve(`still ${worker.state}`), 45000);
    });
  });

async function nextLaunch(t, build) {
  await t.app.leavePage(() => t.page.goto('about:blank'));
  for (let i = 0; i < 150; i++) {
    for (const worker of t.context.serviceWorkers()) {
      try {
        const state = await worker.evaluate(async () => ({
          build: BUILD_ID,
          state: self.registration.active?.state,
          names: await caches.keys(),
        }));
        if (state.build === build && state.state === 'activated') return state;
      } catch {
      }
    }
    await t.page.waitForTimeout(100);
  }
  return null;
}

async function offlineLaunch(t, origin, address, label, expectedBuildId = null) {
  return t.app.offline(async () => {
    await t.page.goto(new URL(address, origin).href, { waitUntil: 'commit', timeout: 20000 });
    await offlineSignIn(t.page, 20000);
    const result = await t.page.evaluate(() => ({
      frame: window.__aacFrame === true,
      path: location.pathname,
      buildId:
        /\/pkg\/([a-f0-9]{12})\//.exec(document.querySelector('link[rel="modulepreload"]')?.getAttribute('href') || '')?.[1] ??
        null,
      text: document.body.innerText.slice(0, 160),
    }));
    await t.check(`${label}: ${address} opens the offline Sign in page`, result.frame, JSON.stringify(result));
    if (expectedBuildId) {
      await t.equal(`${label}: ${address} runs the expected build (no stale shell)`, result.buildId, expectedBuildId);
    }
    return result;
  });
}

export const tests = {
  async 'a cached classic page on a slow first launch moves to the frame by itself (Astra M1)'(t) {
    const builds = await previousRelease(t);
    const origin = new URL(t.page.url()).origin;
    await cachedClassicPage(t);
    await t.app.control({ oldWorker: false, delayClassicMs: SLOW_MS });
    await t.page.goto(new URL('/', origin).href, { waitUntil: 'commit', timeout: 20000 });
    await checkRenderedHome(t, 'the classic page recovers a rendered Home', { address: '/app/home' });
    const state = await t.page.evaluate(() => ({
      path: location.pathname,
      search: location.search,
      classic: localStorage.getItem('aac-frame'),
    }));
    await t.equal('it opens Home in the frame', `${state.path}${state.search}`, '/app/home');
    await t.equal('the classic choice is forgotten', state.classic, null);
    await t.equal('the frame runs the current build', await runningBuild(t.page), builds.current.buildId);
    await t.shot('upgrade-slow-classic-home', 'After the slow first launch: the stored classic page moved itself to the frame (Home, empty test CCS_HOME).');
  },

  async 'the cached classic page keeps its destination (Astra M1)'(t) {
    const builds = await previousRelease(t);
    const origin = new URL(t.page.url()).origin;
    await cachedClassicPage(t);
    await t.app.control({ oldWorker: false, delayClassicMs: SLOW_MS });
    await t.page.goto(new URL('/accounts/claude?e2e&view=accounts', origin).href, { waitUntil: 'commit', timeout: 20000 });
    await frameSignedIn(t, 15000);
    const state = await t.page.evaluate(() => `${location.pathname}${location.search}`);
    await t.equal('the classic address opens its tab with the rest of its query', state, '/app/accounts?e2e');
    await t.equal('the frame runs the current build', await runningBuild(t.page), builds.current.buildId);
  },

  async 'update, close the last client, then an offline launch opens the new copy (Sol M1)'(t) {
    const builds = await previousRelease(t);
    const origin = new URL(t.page.url()).origin;
    const newCache = `aac-shell-${builds.current.shellBuildId}`;
    const precache = stampedPrecache(fs.readFileSync(path.join(builds.current.dir, 'sw.js'), 'utf8')) ?? [];
    await t.goto('/');
    await checkRenderedHome(t, 'the previous worker renders Home before the update', { timeout: 20000 });
    await t.page.waitForTimeout(6000);
    await t.goto('/__upgrade/ready');
    await t.app.control({ oldWorker: false });
    await t.equal('the new worker downloads the whole app and waits', await installOutcome(t), 'installed');
    const stored = await t.page.evaluate(async (name) =>
      (await (await caches.open(name)).keys()).map((r) => {
        const u = new URL(r.url);
        return `${u.pathname}${u.search}`;
      }), newCache);
    await t.check(
      `its copy holds all ${precache.length} addresses before it may replace anything`,
      precache.length > 0 && precache.every((a) => stored.includes(a)),
      JSON.stringify(precache.filter((a) => !stored.includes(a)))
    );
    const active = await nextLaunch(t, builds.current.shellBuildId);
    await t.check('the next launch activates it', !!active, JSON.stringify(active));
    await t.equal('with its own copy whole, the older copy goes', JSON.stringify(active?.names ?? []), JSON.stringify([newCache]));
    for (const address of ['/', '/app/accounts', '/analytics']) {
      await offlineLaunch(t, origin, address, 'next launch, offline', builds.current.buildId);
    }
    await t.shot('upgrade-offline-next-launch', 'The first launch after the update, offline: the frame from the new copy (offline sign-in card).');
  },

  async 'a tab left on the old build is told when a newer worker already serves the app'(t) {
    await t.newContext({ viewport: { width: 1280, height: 900 }, serviceWorkers: 'allow' });
    await t.goto('/__upgrade/ready');
    await t.app.signIn();
    const { builds } = await t.app.control({ uiVersion: 'older', oldWorker: true, delayClassicMs: 0, failPath: null });
    const stale = t.page;
    await stale.evaluate(async () => {
      await navigator.serviceWorker.register('/sw.js');
      await navigator.serviceWorker.ready;
    });
    await stale.waitForFunction(() => !!navigator.serviceWorker.controller, null, { timeout: 15000 });
    await stale.goto(new URL('/', stale.url()).href);
    await checkRenderedHome(t, 'the stale tab renders Home on the old build', { timeout: 20000 });
    await t.equal('the stale tab runs the old build', await runningBuild(stale), builds.older.buildId);
    await t.page.evaluate(async () => {
      await navigator.serviceWorker.ready;
    });
    const second = await t.context.newPage();
    t.run.watch(second);
    try {
      await second.goto(new URL('/__upgrade/ready', stale.url()).href);
      await t.app.control({ uiVersion: 'current', oldWorker: false, delayClassicMs: 0, failPath: null });
      await t.equal('the new worker installs and waits behind the stale tab', await installOutcome({ page: second }), 'installed');
      await second.evaluate(async () => {
        const waiting = (await navigator.serviceWorker.getRegistration('/'))?.waiting;
        waiting?.postMessage({ type: 'activate-now' });
      });
      await second.waitForFunction(() => !!navigator.serviceWorker.controller, null, { timeout: 20000 });
      await stale.waitForFunction(
        () => !!document.querySelector('.new-build'),
        null,
        { timeout: 75000 }
      );
      await t.check(
        'the stale tab is told a new version is ready',
        await stale.evaluate(() => document.querySelector('.new-build')?.textContent.includes('New version') ?? false)
      );
      await t.equal('the stale tab still runs the old build until Reload', await runningBuild(stale), builds.older.buildId);
    } finally {
      await t.app.leavePage(() => second.close(), second);
    }
  },

  async 'a failed download leaves the installed copy in charge (Sol M1)'(t) {
    await previousRelease(t);
    const origin = new URL(t.page.url()).origin;
    await t.goto('/');
    await checkRenderedHome(t, 'the previous worker renders Home before the refused update', { timeout: 20000 });
    await t.page.waitForTimeout(6000);
    await t.goto('/__upgrade/ready');
    await t.app.control({ oldWorker: false, failPath: '/bridge.js' });
    await t.equal('one address fails: the install fails', await installOutcome(t), 'redundant');
    const names = await t.page.evaluate(() => caches.keys());
    await t.equal('the installed copy stays and no partial copy is kept', JSON.stringify(names), JSON.stringify([OLD_CACHE]));
    await offlineLaunch(t, origin, '/', 'after the failed update, offline');
    await t.goto('/__upgrade/ready');
    await t.app.control({ failPath: null });
    await t.equal('the next try installs', await installOutcome(t), 'installed');
    await t.noConsoleErrors('only the refused asset and offline probes may fail', { allow: [/status of 503/] });
  },
};
