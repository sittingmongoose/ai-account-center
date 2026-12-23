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

async function offlineLaunches(t, origin, addresses, label, expectedBuildId = null) {
  return t.app.offline(async () => {
    for (const address of addresses) {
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
    }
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
    await offlineLaunches(t, origin, ['/', '/app/accounts', '/analytics'], 'next launch, offline', builds.current.buildId);
    await t.shot('upgrade-offline-next-launch', 'The first launch after the update, offline: the frame from the new copy (offline sign-in card).');
  },

  async 'a tab left on the old build is told when a newer worker already serves the app'(t) {
    await t.newContext({ viewport: { width: 1280, height: 900 }, serviceWorkers: 'allow' });
    await t.goto('/__upgrade/ready');
    await t.app.signIn();
    const { builds } = await t.app.control({ uiVersion: 'older', oldWorker: false, delayClassicMs: 0, failPath: null });
    const first = t.page;
    await first.evaluate(async () => {
      await navigator.serviceWorker.register('/sw.js');
      await navigator.serviceWorker.ready;
    });
    await first.waitForFunction(() => !!navigator.serviceWorker.controller, null, { timeout: 15000 });
    await first.goto(new URL('/', first.url()).href);
    await checkRenderedHome(t, 'the first tab renders Home on the old build', { timeout: 20000 });
    await t.equal('the first tab runs the old build', await runningBuild(first), builds.older.buildId);
    const second = await t.context.newPage();
    t.run.watch(second);
    let stale = null;
    try {
      await second.goto(new URL('/__upgrade/ready', first.url()).href);
      const olderCache = `aac-shell-${builds.older.shellBuildId}`;
      const currentCache = `aac-shell-${builds.current.shellBuildId}`;
      await first.evaluate(async (name) => {
        const deadline = Date.now() + 30000;
        while (Date.now() < deadline) {
          const cache = await caches.open(name);
          if (await cache.match('/')) return;
          await new Promise((resolve) => setTimeout(resolve, 250));
        }
        throw new Error('older cache never held the shell');
      }, olderCache);
      await second.evaluate(async (name) => {
        const cache = await caches.open(name);
        const keys = (await cache.keys()).map((r) => new URL(r.url).pathname + new URL(r.url).search);
        const html = await (await cache.match('/')).text();
        const jsPath = /\/pkg\/[a-f0-9]{12}\/aac_web\.js/.exec(html)[0];
        const wasmPath = jsPath.replace('aac_web.js', 'aac_web_bg.wasm');
        const cssPath = keys.find((k) => k.startsWith('/app/app.css?v='));
        let jsResponse = await cache.match(jsPath);
        const jsDeadline = Date.now() + 30000;
        while (!jsResponse && Date.now() < jsDeadline) {
          await new Promise((resolve) => setTimeout(resolve, 250));
          jsResponse = await cache.match(jsPath);
        }
        if (!jsResponse) throw new Error('older cache never held the runtime script');
        window.__staleCopy = {
          html,
          js: await jsResponse.text(),
          jsPath,
          wasm: await (await cache.match(wasmPath)).arrayBuffer(),
          wasmPath,
          css: cssPath ? await (await cache.match(cssPath)).text() : null,
          cssPath,
        };
      }, olderCache);
      await t.app.leavePage(() => first.close(), first);
      await t.app.control({ uiVersion: 'current', oldWorker: false, delayClassicMs: 0, failPath: null });
      await second.evaluate(async () => {
        await navigator.serviceWorker.register('/sw.js', { scope: '/', updateViaCache: 'none' });
      });
      await second.evaluate(async ({ currentCache, olderCache }) => {
        const deadline = Date.now() + 45000;
        while (Date.now() < deadline) {
          const names = await caches.keys();
          const reg = await navigator.serviceWorker.getRegistration('/');
          reg?.waiting?.postMessage({ type: 'activate-now' });
          if (reg?.active && !reg.waiting && !reg.installing && names.includes(currentCache) && !names.includes(olderCache)) return;
          await new Promise((resolve) => setTimeout(resolve, 250));
        }
        throw new Error('the new worker never became the only active copy');
      }, { currentCache, olderCache });
      await second.evaluate(async ({ currentCache, decoyCache }) => {
        const copy = window.__staleCopy;
        const current = await caches.open(currentCache);
        const decoy = await caches.open(decoyCache);
        const currentHtml = await (await current.match('/')).text();
        await decoy.put('/', new Response(currentHtml, { headers: { 'Content-Type': 'text/html' } }));
        await current.put('/', new Response(copy.html, { headers: { 'Content-Type': 'text/html' } }));
        await current.put(copy.jsPath, new Response(copy.js, { headers: { 'Content-Type': 'text/javascript' } }));
        await current.put(copy.wasmPath, new Response(copy.wasm, { headers: { 'Content-Type': 'application/wasm' } }));
        if (copy.cssPath) {
          await current.put(copy.cssPath, new Response(copy.css, { headers: { 'Content-Type': 'text/css' } }));
        }
      }, { currentCache, decoyCache: 'aac-shell-0000000000aa' });
      await second.evaluate(async () => {
        await fetch('/sw.js', { cache: 'no-cache' });
      });
      stale = await t.context.newPage();
      t.run.watch(stale);
      await stale.goto(new URL('/', second.url()).href);
      await stale.waitForFunction(
        () => window.__aacFrame === true && !!document.querySelector('.shell'),
        null,
        { timeout: 30000 }
      );
      await t.equal('the reopened tab runs the old build under the new worker', await runningBuild(stale), builds.older.buildId);
      await stale.waitForFunction(
        () => !!document.querySelector('.new-build'),
        null,
        { timeout: 90000 }
      );
      await t.check(
        'the stale tab is told a new version is ready',
        await stale.evaluate(() => document.querySelector('.new-build')?.textContent.includes('New version') ?? false)
      );
      await t.equal('the stale tab still runs the old build until Reload', await runningBuild(stale), builds.older.buildId);
    } finally {
      if (stale) await t.app.leavePage(() => stale.close(), stale);
      await t.app.leavePage(() => second.close(), second);
    }
  },

  async 'a Reload in a tab replaced by a newer worker lands on the new build'(t) {
    await t.newContext({ viewport: { width: 1280, height: 900 }, serviceWorkers: 'allow' });
    await t.goto('/__upgrade/ready');
    await t.app.signIn();
    const { builds } = await t.app.control({ uiVersion: 'older', oldWorker: false, delayClassicMs: 0, failPath: null });
    const first = t.page;
    await first.evaluate(async () => {
      await navigator.serviceWorker.register('/sw.js');
      await navigator.serviceWorker.ready;
    });
    await first.waitForFunction(() => !!navigator.serviceWorker.controller, null, { timeout: 15000 });
    await first.goto(new URL('/', first.url()).href);
    await checkRenderedHome(t, 'the first tab renders Home on the old build', { timeout: 20000 });
    await t.equal('the first tab runs the old build', await runningBuild(first), builds.older.buildId);
    const second = await t.context.newPage();
    t.run.watch(second);
    try {
      await second.goto(new URL('/__upgrade/ready', first.url()).href);
      await t.app.control({ uiVersion: 'current', oldWorker: false, delayClassicMs: 0, failPath: null });
      await second.evaluate(async () => {
        await navigator.serviceWorker.register('/sw.js', { scope: '/', updateViaCache: 'none' });
      });
      await t.equal('the new worker installs and waits', await installOutcome({ page: second }), 'installed');
      await second.evaluate(async () => {
        (await navigator.serviceWorker.getRegistration('/'))?.waiting?.postMessage({ type: 'activate-now' });
      });
      await first.waitForFunction(() => !!document.querySelector('.new-build'), null, { timeout: 30000 });
      await t.check(
        'the replaced tab is told a new version is ready',
        await first.evaluate(() => document.querySelector('.new-build')?.textContent.includes('New version') ?? false)
      );
      await first.evaluate(() => document.querySelector('.new-build .btn.primary')?.click());
      await first.waitForFunction(
        (buildId) => /\/pkg\/([a-f0-9]{12})\//.exec(document.querySelector('link[rel="modulepreload"]')?.getAttribute('href') || '')?.[1] === buildId,
        builds.current.buildId,
        { timeout: 30000 }
      );
      await t.equal('after Reload the tab runs the new build', await runningBuild(first), builds.current.buildId);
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
    await offlineLaunches(t, origin, ['/'], 'after the failed update, offline');
    await t.goto('/__upgrade/ready');
    await t.app.control({ failPath: null });
    await t.equal('the next try installs', await installOutcome(t), 'installed');
    await t.noConsoleErrors('only the refused asset and offline probes may fail', { allow: [/status of 503/] });
  },
};
