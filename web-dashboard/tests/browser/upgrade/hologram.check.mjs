import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { untilInPage } from '../until-in-page.mjs';
import { checkRenderedHome, offlineSignIn, renderedHome } from './home-checks.mjs';

export const SCENES = 'aac-shell-scenes';
const sha256 = bytes => createHash('sha256').update(bytes).digest('hex');

function modelDigest(name) {
  const dir = new URL(`../../../hologram/models/${name}/`, import.meta.url);
  const graph = JSON.parse(readFileSync(new URL('model.json', dir)));
  for (const group of graph.weightsManifest) {
    group.paths = group.paths.map(path => sha256(readFileSync(new URL(path, dir))));
  }
  return sha256(JSON.stringify(graph));
}

async function checkModules(t, label) {
  const models = await t.page.evaluate(async () => {
    const renderer = await window.aacLoadHologram();
    const detector = await window.aacLoadDetector();
    if (typeof renderer.open !== 'function') throw new Error('Missing Hologram renderer');
    const local = async address => {
      const url = new URL(address);
      if (url.protocol !== 'blob:' || url.origin !== location.origin) throw new Error('Nonlocal model asset');
      const response = await fetch(url);
      if (!response.ok) throw new Error('Unreadable model asset');
      return response;
    };
    const digest = async bytes => new Uint8Array(await crypto.subtle.digest('SHA-256', bytes)).toHex();
    const result = {};
    for (const name of ['detector', 'landmarks']) {
      const graph = await (await local(await window.aacHologramModel(name))).json();
      for (const group of graph.weightsManifest) {
        group.paths = await Promise.all(group.paths.map(async path => digest(await (await local(path)).arrayBuffer())));
      }
      result[name] = await digest(new TextEncoder().encode(JSON.stringify(graph)));
    }
    const mesh = await detector.createDetector(new AbortController().signal, error => { throw error; }, () => {},
      { videoWidth: 640, videoHeight: 480 });
    mesh.dispose();
    return result;
  });
  for (const name of ['detector', 'landmarks']) {
    await t.equal(`${label} loads the packaged ${name} graph and all local shards`, models[name], modelDigest(name));
  }
}

export function rendererBuild(build) {
  if (!build) throw new Error('Rebuild the dashboard with the Hologram page fingerprint before this check');
  const read = path => readFileSync(join(build.dir, path));
  const manifest = JSON.parse(read('ui-build-manifest.json'));
  const wasm = sha256(read(build.wasmPath));
  if (wasm !== manifest.wasm.sha256 || build.wasmPath !== `pkg/${wasm.slice(0, 12)}/aac_web_bg.wasm`) {
    throw new Error('The packaged runtime does not match the WASM fingerprint');
  }
  const asset = name => {
    const file = manifest.files.find(file => file.path.endsWith('/' + name));
    const hash = sha256(read(file.path));
    if (hash !== file.sha256 || file.path !== `pkg/${hash.slice(0, 12)}/${name}`) {
      throw new Error(`Incorrect packaged content hash for ${file.path}`);
    }
    return '/' + file.path;
  };
  const recordings = manifest.files.filter(file => file.path.endsWith('.mp3')).map(file => asset(file.path.split('/').at(-1)));
  if (new Set(recordings).size !== 17) throw new Error('Expected eight songs, eight soundscapes and the touch recording');
  const modules = ['hologram', 'detector', 'landscapes', 'scenery', 'acoustics'].map(name => asset(name + '.mjs'));
  return {
    recordings,
    scenes: [...modules, ...recordings].sort(),
    wasm,
    runtime: `/pkg/${build.buildId}/aac_web.js`,
    css: sha256(read('app/app.css')),
    renderer: asset('hologram.mjs'),
    landscapes: asset('landscapes.mjs'),
    scenery: asset('scenery.mjs'),
    acoustics: asset('acoustics.mjs'),
    detector: asset('detector.mjs'),
    page: /data-aac-page="([a-f0-9]{12})"/.exec(read('app/index.html'))[1],
    cache: 'aac-shell-' + build.shellBuildId,
  };
}

async function onlyInstalledShell(names) {
  const reg = await navigator.serviceWorker.getRegistration('/');
  return !!navigator.serviceWorker.controller && reg?.active?.state === 'activated' &&
    !reg.waiting && !reg.installing && (await caches.keys()).sort().join() === names;
}

const isSceneFile = path => /^\/pkg\/[a-f0-9]{12}\/[^/]+\.(?:mjs|mp3)$/.test(path);

const storedScenes = async page => (await page.evaluate(async name =>
  (await (await caches.open(name)).keys()).map(key => new URL(key.url).pathname).sort(), SCENES)).filter(isSceneFile).join();

const onlyTheseStored = async ({ name, paths }) =>
  (await (await caches.open(name)).keys()).map(key => new URL(key.url).pathname).sort().join() === paths;

const sceneFiles = delivered => delivered.map(({ path }) => path).filter(isSceneFile);

async function startRelease(t, uiVersion, { serviceWorkers = 'allow', prepare } = {}) {
  await t.newContext({ viewport: { width: 1280, height: 900 }, serviceWorkers });
  await t.goto('/__upgrade/ready');
  await t.app.signIn();
  const { builds } = await t.app.control({
    uiVersion, oldWorker: false, delayClassicMs: 0, failPath: null, omitContentTypePath: null, sceneFault: null, homeFixture: true,
  });
  await prepare?.();
  await t.goto('/app/home');
  await checkRenderedHome(t, `${uiVersion} renders Home`, { timeout: 30000, hard: true });
  if (serviceWorkers === 'allow') {
    await untilInPage(t, `the ${uiVersion} worker holds its whole dashboard`, onlyInstalledShell, `aac-shell-${builds[uiVersion].shellBuildId}`,
      { timeout: 45000, hard: true });
  }
  return { ...builds, prior: rendererBuild(builds.priorRenderer), next: rendererBuild(builds.current) };
}

export async function openScene(t, label) {
  await t.page.locator('.holo-entry:visible').click();
  await t.until(`${label}: the scene opens`, () => !!document.querySelector('.hx[open] [data-ui="value"]')?.textContent,
    null, { timeout: 30000, hard: true });
  await t.painted('.hx[open] [data-ui="canvas"]');
}

export async function closeScene(t) {
  await t.page.locator('.hx[open] [data-ui="exit"]').click();
  await t.page.locator('.hx').waitFor({ state: 'detached' });
}

export async function keepsScenes(t, label, build) {
  await untilInPage(t, `${label}: every scene file is stored`, async ({ name, scenes }) => {
    const keys = await (await caches.open(name)).keys();
    return scenes.every(path => keys.some(key => new URL(key.url).pathname === path));
  }, { name: SCENES, scenes: build.scenes }, { timeout: 45000, hard: true });
}

async function takeUpdate(t, build) {
  const resumed = Date.now();
  await resumeWhileEditing(t.page, build);
  await t.until('the update is offered', () => !!document.querySelector('.new-build button.primary'), null, { timeout: 45000, hard: true });
  const pressed = Date.now();
  await t.app.leavePage(() => Promise.all([
    t.page.waitForEvent('load', { timeout: 30000 }),
    t.page.click('.new-build button.primary'),
  ]));
  const waits = { offer: pressed - resumed, reload: Date.now() - pressed };
  await checkRenderedHome(t, 'Reload renders Home', { timeout: 20000, hard: true });
  await t.equal('Reload runs the update', await t.page.evaluate(() =>
    document.querySelector('link[rel="modulepreload"]').dataset.aacPage), build.page);
  return waits;
}

async function checkRenderer(t, label, build, prior) {
  const state = await t.page.evaluate(async path => {
    const link = document.querySelector('link[rel="modulepreload"]');
    const renderer = await window.aacLoadHologram();
    return {
      runtime: link.getAttribute('href'),
      page: link.dataset.aacPage,
      expected: typeof renderer.open === 'function' && renderer === await import(path),
      prior: renderer.aacPriorRenderer === true,
    };
  }, build.renderer);
  await t.equal(`${label} uses the unchanged runtime`, state.runtime, build.runtime);
  await t.equal(`${label} has the expected page stamp`, state.page, build.page);
  await t.check(`${label} imports its own renderer`, state.expected && state.prior === prior, JSON.stringify(state));
}

async function resumeWhileEditing(page, current) {
  await page.evaluate(() => {
    const input = document.getElementById('kit-hologram-note') ?? document.createElement('textarea');
    input.id = 'kit-hologram-note';
    if (!input.isConnected) document.body.append(input);
    input.focus();
  });
  await resume(page, current);
}

async function resume(page, current) {
  const home = new URL('/app/home', page.url()).href;
  const [response] = await Promise.all([
    page.waitForResponse(r => r.url() === home && r.request().resourceType() === 'fetch', { timeout: 10000 }),
    page.evaluate(() => document.dispatchEvent(new Event('visibilitychange'))),
  ]);
  if (response.status() !== 200 || !(await response.text()).includes(`data-aac-page="${current.page}"`)) {
    throw new Error('The resumed tab did not receive the updated page fingerprint');
  }
}

async function onlyTheseFailed(t, label, paths) {
  const expected = t.run.events.failedRequests.slice(t.requestStart).filter(({ url }) => paths.includes(new URL(url).pathname));
  await t.app.cancelledReads(`requests: ${label}`, { allow: expected });
  await t.noConsoleErrors(`console: ${label}`, { allow: paths.map(path => new RegExp(path.replaceAll('.', '\\.'))) });
}

async function emptyBrowserCache(t) {
  const cdp = await t.context.newCDPSession(t.page);
  await cdp.send('Network.clearBrowserCache');
  await cdp.detach();
}

async function checkOfflineRetry(t, path, loader, entry) {
  const retry = path + '?retry=2';
  const first = await t.page.evaluate(async ({ cacheName, path, retry, loader }) => {
    const cache = await caches.open(cacheName);
    const saved = await cache.match(path);
    if (!saved?.ok || await caches.match(retry)) throw new Error('Expected only the canonical module in the cache');
    const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', await saved.clone().arrayBuffer())).toHex();
    if (!path.startsWith(`/pkg/${digest.slice(0, 12)}/`)) throw new Error('Wrong cached module bytes for ' + path);
    await cache.put(path, new Response('throw new Error("fixture interrupted import")', {
      headers: { 'Content-Type': 'text/javascript' },
    }));
    try {
      await window[loader]();
      return 'unexpected success';
    } catch (error) {
      return error.message;
    } finally {
      await cache.put(path, saved);
    }
  }, { cacheName: SCENES, path, retry, loader });
  await t.check(`${loader} never runs a damaged saved module`, first.startsWith('Failed to fetch dynamically imported module'), first);
  const url = new URL(retry, t.page.url()).href;
  const [response, loaded] = await Promise.all([
    t.page.waitForResponse(r => r.url() === url && r.request().resourceType() === 'script', { timeout: 10000 }),
    t.page.evaluate(async ({ loader, entry, retry }) => {
      const module = await window[loader]();
      return {
        offline: await fetch('/api/auth/check', { cache: 'no-store' }).then(() => false, () => true),
        controlled: !!navigator.serviceWorker.controller,
        available: typeof module[entry] === 'function',
        fresh: !module.aacPriorRenderer,
        canonical: !(await caches.match(retry)),
      };
    }, { loader, entry, retry }),
  ]);
  await t.check(`${loader} retries offline from the canonical cached module`,
    response.status() === 200 && Object.values(loaded).every(Boolean),
    JSON.stringify({ url, status: response.status(), ...loaded }));
}

async function checkDeferredTab(t, tab, opened, prior, current) {
  await untilInPage(t, 'the other tab sees the finished takeover', onlyInstalledShell, [current.cache, SCENES].join(), { root: tab, timeout: 15000, hard: true });
  await t.equal('Later preserves the other document through takeover', await tab.evaluate(() => performance.timeOrigin), opened);
  const state = await tab.evaluate(async ({ renderer, detector, landscapes, scenery, acoustics, recordings, cache }) => {
    const extra = [landscapes, scenery, acoustics];
    const unused = [renderer, detector, ...extra, ...recordings].every(path => !performance.getEntriesByName(new URL(path, location.href).href).length);
    const first = await window.aacLoadHologram();
    const model = await window.aacLoadDetector();
    const matches = async path => {
      const saved = await caches.match(path, { cacheName: cache });
      const retry = await fetch(path + '?retry=2', { cache: 'reload' });
      const digest = async response => new Uint8Array(await crypto.subtle.digest('SHA-256', await response.arrayBuffer())).toHex();
      if (!saved?.ok || !retry.ok) return false;
      if (path.endsWith('.mp3') && [saved, retry].some(result => result.headers.get('content-type')?.split(';')[0] !== 'audio/mpeg')) return false;
      const hash = await digest(saved);
      return path.startsWith(`/pkg/${hash.slice(0, 12)}/`) && hash === await digest(retry);
    };
    const verified = [];
    for (const path of recordings) if (await matches(path)) verified.push(path);
    return {
      unused, recordings: verified.length, offer: !!document.querySelector('.new-build'),
      artwork: (await Promise.all(extra.map(matches))).every(Boolean),
      offline: !navigator.onLine,
      page: document.querySelector('link[rel="modulepreload"]').dataset.aacPage,
      renderer: first === await import(renderer) && first.aacPriorRenderer && await matches(renderer),
      detector: model === await import(detector) && typeof model.createDetector === 'function' && await matches(detector),
    };
  }, { ...prior, cache: SCENES });
  await t.check('the deferred tab first loads all five modules offline after takeover', state.unused && state.offline &&
    state.page === prior.page && state.renderer && state.detector && state.artwork, JSON.stringify(state));
  await t.check('The other tab keeps Later after the new worker takes over', !state.offer);
  await t.equal('all seventeen recordings keep their content hashes and audio type offline after takeover', state.recordings, 17);
}

async function checkSongRepair(t, build) {
  const path = build.recordings.find(p => p.endsWith('/score-heat.mp3'));
  const state = await t.page.evaluate(async ({ name, path }) => {
    const cache = await caches.open(name);
    const original = await (await cache.match(path)).arrayBuffer();
    const digest = async data => new Uint8Array(await crypto.subtle.digest('SHA-256', data)).toHex();
    const expected = await digest(original);
    const damaged = original.slice(0, -1024);
    await cache.put(path, new Response(damaged, { headers: { 'Content-Type': 'audio/mpeg' } }));
    const before = await digest(await (await cache.match(path)).arrayBuffer());
    const fresh = await fetch(path);
    const repaired = await digest(await (await cache.match(path)).arrayBuffer());
    return fresh.ok && path.includes(expected.slice(0, 12)) && before !== expected &&
      await digest(await fresh.arrayBuffer()) === expected && repaired === expected;
  }, { name: SCENES, path });
  await t.check('A damaged Atlantic Light song is replaced with the verified original on the next online play', state);
  for (const suffix of ['', '?retry=2']) {
    const result = await t.page.evaluate(async ({ name, path, suffix }) => {
      const cache = await caches.open(name);
      const digest = async res => res?.ok && new Uint8Array(await crypto.subtle.digest('SHA-256', await res.arrayBuffer())).toHex();
      const expected = await digest(await cache.match(path));
      if (!expected || !await cache.delete(path)) throw new Error('The original recording is missing');
      const delivered = await digest(await fetch(path + suffix));
      const repaired = await digest(await cache.match(path));
      return {
        delivered: delivered === expected,
        restored: repaired === expected,
        canonical: !await cache.match(path + '?retry=2'),
      };
    }, { name: SCENES, path, suffix });
    await t.check('A missing Atlantic Light song recovers its offline copy on ' + (suffix ? 'retry' : 'first play'),
      Object.values(result).every(Boolean), JSON.stringify(result), { hard: true });
  }
}

export const tests = {
  async 'a visitor who never opens Hologram downloads none of it, at the first visit and at an update'(t) {
    const { prior, next } = await startRelease(t, 'priorRenderer');
    await t.page.evaluate(() => window.aacKeepScenes());
    const visit = await t.app.control({ uiVersion: 'current' });
    await t.check('the first visit downloads the dashboard', visit.delivered.some(({ path }) => path === prior.runtime));
    await t.equal('the first visit downloads no Hologram file', sceneFiles(visit.delivered).join(), '');
    await takeUpdate(t, next);
    await untilInPage(t, 'the updated dashboard is all that is stored', onlyInstalledShell, next.cache, { timeout: 15000, hard: true });
    await t.page.evaluate(() => window.aacKeepScenes());
    const update = await t.app.control({});
    await t.check('the update downloads its own page', update.delivered.some(({ path }) => path === '/app/home'));
    await t.equal('the update downloads no Hologram file', sceneFiles(update.delivered).join(), '');
  },

  async 'an opened Hologram plays offline and its update downloads the changed file alone, beside a tab that stays'(t) {
    const { prior, next: current } = await startRelease(t, 'priorRenderer');
    let deferred;
    try {
      await t.equal('the WASM bytes match', prior.wasm, current.wasm);
      await t.equal('the WASM address matches', prior.runtime, current.runtime);
      await t.equal('the stylesheet is unchanged', prior.css, current.css);
      await t.equal('the detector is unchanged', prior.detector, current.detector);
      for (const key of ['renderer', 'page', 'cache']) {
        await t.check(`the renderer update changes the ${key}`, prior[key] !== current[key], prior[key]);
      }
      await checkRenderer(t, 'The original tab', prior, true);
      await t.check('Both the Skyline recording and a runtime lookalike precede the initial preload', await t.page.evaluate(() => {
        const beforeRuntime = document.head.innerHTML.split('<link rel="modulepreload"')[0];
        return beforeRuntime.includes('/score-skyline.mp3') && beforeRuntime.includes('/aac_web.js.map');
      }));
      await openScene(t, 'The first opening');
      await keepsScenes(t, 'The first opening', prior);
      await closeScene(t);
      const { delivered } = await t.app.control({});
      await t.equal('the first opening downloads every scene file once', sceneFiles(delivered).sort().join(), prior.scenes.join());
      await t.app.offline(async () => {
        await openScene(t, 'Without a connection');
        await closeScene(t);
      });
      await t.page.waitForTimeout(5500);
      await t.check('The unchanged package stays quiet through the initial update check', !(await t.page.$('.new-build')));
      const opened = await t.page.evaluate(() => performance.timeOrigin);
      await t.app.control({ uiVersion: 'current' });
      await resumeWhileEditing(t.page, current);
      await t.until('a Hologram-only update offers Reload', () => !!document.querySelector('.new-build button.primary'),
        null, { timeout: 45000, hard: true });
      await t.check('the complete update waits without replacing the active tab', await t.page.evaluate(async () => {
        const reg = await navigator.serviceWorker.getRegistration('/');
        return reg.waiting?.state === 'installed' && document.activeElement?.tagName === 'TEXTAREA';
      }));
      await t.equal('the waiting update leaves the stored scene alone', await storedScenes(t.page), prior.scenes.join());
      await t.page.click('.new-build button[aria-label="Later"]');
      await t.until('Later closes the offer', () => !document.querySelector('.new-build'), null, { hard: true });
      await resumeWhileEditing(t.page, current);
      await t.page.waitForTimeout(500);
      await t.check('another check of the dismissed version keeps the offer closed', !(await t.page.$('.new-build')));
      await t.equal('the offer and dismissal keep the original document open', await t.page.evaluate(() => performance.timeOrigin), opened);
      await checkRenderer(t, 'After Later', prior, true);
      await resumeWhileEditing(t.page, current);
      await checkRenderer(t, 'After a second resume', prior, true);
      await t.check('Later still hides this version after two resumes', !(await t.page.$('.new-build')));

      deferred = await t.context.newPage();
      t.run.watch(deferred);
      await deferred.goto(t.page.url());
      await deferred.waitForFunction(renderedHome, null, { timeout: 30000 });
      const deferredOpened = await deferred.evaluate(() => performance.timeOrigin);
      await deferred.click('.new-build button[aria-label="Later"]', { timeout: 15000 });
      await deferred.waitForSelector('.new-build', { state: 'detached' });
      await t.page.bringToFront();
      await t.app.leavePage(() => t.page.reload());
      await checkRenderedHome(t, 'a plain reload keeps Home usable', { hard: true });
      await checkRenderer(t, 'Before accepting the waiting update', prior, true);
      await takeUpdate(t, current);
      await checkRenderer(t, 'After Reload', current, false);
      await untilInPage(t, 'only the updated worker, its shell and the scenes remain', onlyInstalledShell,
        [current.cache, SCENES].join(), { timeout: 15000, hard: true });
      await openScene(t, 'After the update');
      await keepsScenes(t, 'After the update', current);
      await closeScene(t);
      const update = await t.app.control({});
      await t.equal('the update downloads the changed scene file alone', sceneFiles(update.delivered).join(), current.renderer);
      await t.equal('the tab that stays keeps its own scene file', await storedScenes(t.page),
        [...new Set([...prior.scenes, ...current.scenes])].sort().join());
      await checkSongRepair(t, current);
      const home = t.page.url();
      await t.app.leavePage(() => t.page.goto('about:blank'));
      await t.app.offline(async () => {
        await checkDeferredTab(t, deferred, deferredOpened, prior, current);
        await t.app.leavePage(() => deferred.close(), deferred);
        deferred = null;
        await t.page.goto(home, { waitUntil: 'commit', timeout: 20000 });
        await offlineSignIn(t.page, 20000);
        await untilInPage(t, 'once the older tab is closed, the next start lets its scene file go', onlyTheseStored,
          { name: SCENES, paths: current.scenes.join() }, { timeout: 15000 });
        await emptyBrowserCache(t);
        await onlyTheseFailed(t, 'nothing failed before the damaged modules', []);
        await checkOfflineRetry(t, current.acoustics, 'aacLoadAcoustics', 'soundscape');
        await checkOfflineRetry(t, current.landscapes, 'aacLoadLandscapes', 'bindScenery');
        await checkOfflineRetry(t, current.scenery, 'aacLoadScenery', 'aacWorldMap');
        await checkOfflineRetry(t, current.renderer, 'aacLoadHologram', 'open');
        await checkOfflineRetry(t, current.detector, 'aacLoadDetector', 'createDetector');
        await t.app.leavePage(() => t.page.goto('about:blank'));
      });
      await onlyTheseFailed(t, 'only the damaged modules failed',
        [current.acoustics, current.landscapes, current.scenery, current.renderer, current.detector]);
    } finally {
      if (deferred) await t.app.leavePage(() => deferred.close(), deferred);
    }
  },

  async 'a return to an open Hologram leaves it playing, and the first return after closing it runs the update'(t) {
    const { next } = await startRelease(t, 'priorRenderer');
    await openScene(t, 'Before the update');
    const opened = await t.page.evaluate(() => performance.timeOrigin);
    await t.app.control({ uiVersion: 'current' });
    await resume(t.page, next);
    await t.until('the complete update is only offered', () => !!document.querySelector('.new-build button.primary'),
      null, { timeout: 45000, hard: true });
    await t.check('the open scene keeps playing', await t.page.evaluate(started =>
      performance.timeOrigin === started && !!document.querySelector('.hx[open] [data-ui="value"]')?.textContent, opened));
    await closeScene(t);
    await t.app.leavePage(() => Promise.all([
      t.page.waitForEvent('load', { timeout: 30000 }),
      resume(t.page, next),
    ]));
    await checkRenderedHome(t, 'the return after closing renders Home', { timeout: 20000, hard: true });
    await t.equal('the return after closing runs the update', await t.page.evaluate(() =>
      document.querySelector('link[rel="modulepreload"]').dataset.aacPage), next.page);
  },

  async 'Hologram loads from the dashboard alone, and an update that cannot fetch its detector keeps the saved one'(t) {
    const external = new Set();
    let origin;
    const observe = request => {
      const url = new URL(request.url());
      if (/^https?:$/.test(url.protocol) && url.origin !== origin) external.add(url.origin);
    };
    const { next } = await startRelease(t, 'older', { prepare() {
      origin = new URL(t.page.url()).origin;
      t.context.on('request', observe);
    } });
    try {
      await checkModules(t, 'First visit');
      await openScene(t, 'First visit');
      await keepsScenes(t, 'First visit', next);
      await closeScene(t);
      await t.app.control({ uiVersion: 'current', failPath: next.detector });
      await takeUpdate(t, next);
      await t.app.leavePage(() => t.page.goto('about:blank'));
      await t.app.offline(async () => {
        await t.page.goto(origin + '/app/home', { waitUntil: 'commit', timeout: 20000 });
        await offlineSignIn(t.page, 20000);
        await t.equal('offline launch runs the updated runtime', await t.page.evaluate(() =>
          document.querySelector('link[rel="modulepreload"]')?.getAttribute('href')), next.runtime);
        await t.equal('all five modules and seventeen recordings survive', await storedScenes(t.page), next.scenes.join());
        await checkModules(t, 'Offline restart');
      });
      await t.check('all runtime requests stay on the dashboard origin', external.size === 0, [...external].join(', '));
    } finally {
      t.context.off('request', observe);
      await t.app.control({ failPath: null });
    }
  },

  async 'at five megabits per second an opened Hologram leaves the update complete when it is offered'(t) {
    const { prior, next } = await startRelease(t, 'priorRenderer');
    await openScene(t, 'The first opening');
    await keepsScenes(t, 'The first opening', prior);
    await closeScene(t);
    await t.app.control({ uiVersion: 'current', bytesPerSecond: 625000 });
    try {
      const { offer, reload } = await takeUpdate(t, next);
      const { delivered } = await t.app.control({});
      const bytes = delivered.reduce((sum, file) => sum + file.bytes, 0);
      await t.check('the offer waits for the update, not for its limit of thirty seconds', offer < 30000, `${offer} ms, ${bytes} bytes`);
      await t.check('Reload takes over at once instead of waiting for the download', reload < 10000, `${reload} ms`);
    } finally {
      await t.app.control({ bytesPerSecond: 0 });
    }
  },

  async 'thirty megabytes of storage hold the dashboard and its update, and the scene plays from the server'(t) {
    let storage;
    const { next } = await startRelease(t, 'priorRenderer', { async prepare() {
      storage = await t.context.newCDPSession(t.page);
      await storage.send('Storage.overrideQuotaForOrigin', { origin: new URL(t.page.url()).origin, quotaSize: 30 * 1024 * 1024 });
    } });
    try {
      await openScene(t, 'With little storage');
      await t.until('the download stops at the limit', () => !localStorage.getItem('aac-keeps-scenes'), null, { timeout: 45000, hard: true });
      await closeScene(t);
      await t.app.control({ uiVersion: 'current' });
      await takeUpdate(t, next);
      await openScene(t, 'After the update');
      await closeScene(t);
    } finally {
      await storage.detach();
    }
  },

  async 'a page without a service worker opens the scene of the release it was just updated to'(t) {
    const { next } = await startRelease(t, 'priorRenderer', { serviceWorkers: 'block', prepare: () =>
      t.context.addInitScript(() => delete Navigator.prototype.serviceWorker) });
    await t.app.control({ uiVersion: 'current' });
    await t.app.leavePage(() => Promise.all([
      t.page.waitForEvent('load', { timeout: 30000 }),
      t.page.evaluate(() => document.dispatchEvent(new Event('visibilitychange'))),
    ]));
    await checkRenderedHome(t, 'the resumed page updates itself', { timeout: 20000, hard: true });
    await openScene(t, 'After the update');
    const { delivered } = await t.app.control({});
    await t.check('the scene comes from the server', delivered.some(({ path }) => path === next.renderer));
    await t.equal('nothing is stored', await t.page.evaluate(async () => (await caches.keys()).length), 0);
  },
};

for (const kind of ['missing', 'silent', 'short']) {
  tests[`an update lands while a Hologram file is ${kind}, and the scene opens once it is served`] = async t => {
    const { prior, next } = await startRelease(t, 'priorRenderer');
    try {
      await t.app.control({ sceneFault: { path: prior.scenery, kind } });
      await Promise.all([
        t.page.waitForRequest(request => new URL(request.url()).pathname === prior.scenery, { timeout: 30000 }),
        t.page.locator('.holo-entry:visible').click(),
      ]);
      if (kind !== 'silent') {
        await t.until('the page says that the scene could not start', () =>
          document.body.innerText.includes('Hologram unavailable'), null, { timeout: 30000, hard: true });
      }
      await t.check('Home stays usable', await t.page.evaluate(renderedHome));
      await t.app.control({ uiVersion: 'current' });
      const { reload } = await takeUpdate(t, next);
      await t.check('Reload takes over at once instead of waiting ten seconds for the file', reload < 10000, `${reload} ms`);
      await untilInPage(t, 'the updated dashboard is whole', onlyInstalledShell, [next.cache, SCENES].join(), { timeout: 15000, hard: true });
      await t.app.control({ sceneFault: null });
      await openScene(t, 'Once the file is served');
      await closeScene(t);
      await onlyTheseFailed(t, 'only the faulty Hologram file failed', [prior.scenery]);
    } finally {
      await t.app.control({ sceneFault: null });
    }
  };
}
