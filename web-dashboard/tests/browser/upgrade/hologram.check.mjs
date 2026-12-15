import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { checkRenderedHome, offlineSignIn, renderedHome } from './home-checks.mjs';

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
    const mesh = await detector.createDetector(new AbortController().signal, error => { throw error; });
    mesh.dispose();
    return result;
  });
  for (const name of ['detector', 'landmarks']) {
    await t.equal(`${label} loads the packaged ${name} graph and all local shards`, models[name], modelDigest(name));
  }
}

async function interruptedUpdate(page) {
  return page.evaluate(async () => {
    const registration = await navigator.serviceWorker.getRegistration('/');
    const outcome = new Promise(resolve => {
      registration.addEventListener('updatefound', () => {
        const worker = registration.installing;
        const changed = () => {
          if (worker.state !== 'installing') resolve(worker.state);
        };
        worker.addEventListener('statechange', changed);
        changed();
      }, { once: true });
      setTimeout(() => resolve('update timed out'), 45000);
    });
    await registration.update();
    return outcome;
  });
}

function rendererBuild(build) {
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
  return {
    recordings,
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

async function onlyInstalledShell(name) {
  const reg = await navigator.serviceWorker.getRegistration('/');
  return !!navigator.serviceWorker.controller && reg?.active?.state === 'activated' &&
    !reg.waiting && !reg.installing && (await caches.keys()).join() === name;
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
  const home = new URL('/app/home', page.url()).href;
  const [response] = await Promise.all([
    page.waitForResponse(r => r.url() === home && r.request().resourceType() === 'fetch', { timeout: 10000 }),
    page.evaluate(() => {
      const input = document.getElementById('kit-hologram-note') ?? document.createElement('textarea');
      input.id = 'kit-hologram-note';
      if (!input.isConnected) document.body.append(input);
      input.focus();
      document.dispatchEvent(new Event('visibilitychange'));
    }),
  ]);
  if (response.status() !== 200 || !(await response.text()).includes(`data-aac-page="${current.page}"`)) {
    throw new Error('The resumed tab did not receive the updated page fingerprint');
  }
}

async function checkOfflineRetry(t, build, path, loader, entry) {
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
  }, { cacheName: build.cache, path, retry, loader });
  await t.equal(`${loader} sees the interrupted first import`, first, 'fixture interrupted import');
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
  await tab.waitForFunction(onlyInstalledShell, current.cache, { timeout: 15000 });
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
  }, { ...prior, cache: current.cache });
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
  }, { name: build.cache, path });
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
    }, { name: build.cache, path, suffix });
    await t.check('A missing Atlantic Light song recovers its offline copy on ' + (suffix ? 'retry' : 'first play'),
      Object.values(result).every(Boolean), JSON.stringify(result), { hard: true });
  }
}

export const tests = {
  async 'Hologram retains the prior shell when an entire download is one kilobyte short'(t) {
    await t.newContext({ viewport: { width: 1280, height: 900 }, serviceWorkers: 'allow' });
    await t.goto('/__upgrade/ready');
    await t.app.signIn();
    const { builds } = await t.app.control({
      uiVersion: 'priorRenderer', oldWorker: false, delayClassicMs: 0, failPath: null, shortSong: false, homeFixture: false,
    });
    const prior = rendererBuild(builds.priorRenderer);
    const current = rendererBuild(builds.current);
    const path = current.recordings.find(p => p.endsWith('/score-heat.mp3'));
    const expected = readFileSync(join(builds.current.dir, path)).length;
    const url = new URL(path, t.page.url()).href;
    try {
      await t.goto('/app/home');
      await checkRenderedHome(t, 'Home opens before the damaged update', { timeout: 30000, hard: true });
      await t.until('the working shell is complete', onlyInstalledShell, prior.cache, { timeout: 45000, hard: true });
      await t.app.leavePage(() => t.goto('/__upgrade/ready'));
      await t.app.control({ uiVersion: 'current', shortSong: true });
      const [response, outcome] = await Promise.all([
        t.context.waitForEvent('response', {
          predicate: res => res.url() === url && res.status() === 200 && !!res.request().serviceWorker(),
          timeout: 45000,
        }),
        interruptedUpdate(t.page),
      ]);
      await t.equal('The worker received an HTTP success with a shortened body', Number(response.headers()['content-length']), expected - 1024);
      await t.equal('An incomplete score blocks installation', outcome, 'redundant');
      await t.until('the prior app is the only installed copy', onlyInstalledShell, prior.cache, { timeout: 15000, hard: true });
      const whole = await t.page.evaluate(async ({ name, path }) => {
        const bytes = await (await caches.match(path, { cacheName: name })).arrayBuffer();
        return new Uint8Array(await crypto.subtle.digest('SHA-256', bytes)).toHex();
      }, { name: prior.cache, path });
      await t.equal('Atlantic Light keeps the original music after a failed update', whole, sha256(readFileSync(join(builds.current.dir, path))));
      await t.app.control({ shortSong: false });
      await t.equal('A repaired update finishes downloading', await interruptedUpdate(t.page), 'installed');
    } finally {
      await t.app.control({ uiVersion: 'current', shortSong: false });
    }
  },

  async 'Hologram-only update is offered to an open tab, dismissed, reloaded and retried offline'(t) {
    await t.newContext({ viewport: { width: 1280, height: 900 }, serviceWorkers: 'allow' });
    await t.goto('/__upgrade/ready');
    await t.app.signIn();
    const { builds } = await t.app.control({
      uiVersion: 'priorRenderer', oldWorker: false, delayClassicMs: 0, failPath: null, omitContentTypePath: null, homeFixture: false,
    });
    let deferred;
    try {
      const prior = rendererBuild(builds.priorRenderer);
      const current = rendererBuild(builds.current);
      await t.equal('the WASM bytes match', prior.wasm, current.wasm);
      await t.equal('the WASM address matches', prior.runtime, current.runtime);
      await t.equal('the stylesheet is unchanged', prior.css, current.css);
      await t.equal('the detector is unchanged', prior.detector, current.detector);
      for (const key of ['renderer', 'page', 'cache']) {
        await t.check(`the renderer update changes the ${key}`, prior[key] !== current[key], prior[key]);
      }
      await t.goto('/app/home');
      await checkRenderedHome(t, 'Home opens with the prior renderer', { timeout: 30000, hard: true });
      await t.until('the prior shell controls Home', onlyInstalledShell, prior.cache, { timeout: 45000, hard: true });
      await checkRenderer(t, 'The original tab', prior, true);
      await t.check('Both the Skyline recording and a runtime lookalike precede the initial preload', await t.page.evaluate(() => {
        const beforeRuntime = document.head.innerHTML.split('<link rel="modulepreload"')[0];
        return beforeRuntime.includes('/score-skyline.mp3') && beforeRuntime.includes('/aac_web.js.map');
      }));
      await t.page.waitForTimeout(5500);
      await t.check('The unchanged package stays quiet through the initial update check', !(await t.page.$('.new-build')));
      const opened = await t.page.evaluate(() => performance.timeOrigin);
      await t.app.control({ uiVersion: 'current' });
      await resumeWhileEditing(t.page, current);
      await t.until('a Hologram-only update offers Reload', () => !!document.querySelector('.new-build button.primary'),
        null, { timeout: 45000, hard: true });
      const ready = await t.page.evaluate(async ({ prior, current }) => {
        const reg = await navigator.serviceWorker.getRegistration('/');
        return reg.waiting?.state === 'installed' && document.activeElement?.tagName === 'TEXTAREA' &&
          (await caches.match(prior.renderer, { cacheName: prior.cache }))?.ok &&
          (await caches.match(current.renderer, { cacheName: current.cache }))?.ok;
      }, { prior, current });
      await t.check('the complete update waits without replacing the active tab', ready);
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
      await resumeWhileEditing(t.page, current);
      await t.until('the fresh document can accept the waiting version', () => !!document.querySelector('.new-build'),
        null, { timeout: 15000, hard: true });
      await t.app.leavePage(() => Promise.all([
        t.page.waitForEvent('load', { timeout: 30000 }),
        t.page.click('.new-build button.primary'),
      ]));
      await checkRenderedHome(t, 'Reload keeps the signed-in session', { hard: true });
      await checkRenderer(t, 'After Reload', current, false);
      await t.until('only the updated worker and shell remain', onlyInstalledShell, current.cache, { hard: true });
      await checkSongRepair(t, current);
      const home = t.page.url();
      await t.app.leavePage(() => t.page.goto('about:blank'));
      await t.app.offline(async () => {
        await checkDeferredTab(t, deferred, deferredOpened, prior, current);
        await t.page.goto(home, { waitUntil: 'commit', timeout: 20000 });
        await offlineSignIn(t.page, 20000);
        await checkOfflineRetry(t, current, current.acoustics, 'aacLoadAcoustics', 'soundscape');
        await checkOfflineRetry(t, current, current.landscapes, 'aacLoadLandscapes', 'bindScenery');
        await checkOfflineRetry(t, current, current.scenery, 'aacLoadScenery', 'aacWorldMap');
        await checkOfflineRetry(t, current, current.renderer, 'aacLoadHologram', 'open');
        await checkOfflineRetry(t, current, current.detector, 'aacLoadDetector', 'createDetector');
      });
    } finally {
      if (deferred) await t.app.leavePage(() => deferred.close(), deferred);
      await t.app.control({ uiVersion: 'current' });
    }
  },

  async 'Hologram loads locally on first visit and offline after an interrupted detector update'(t) {
    await t.newContext({ viewport: { width: 1280, height: 900 }, serviceWorkers: 'allow' });
    await t.goto('/__upgrade/ready');
    await t.app.signIn();
    const origin = new URL(t.page.url()).origin;
    const { builds } = await t.app.control({
      uiVersion: 'older', oldWorker: false, delayClassicMs: 0, failPath: null, omitContentTypePath: null, homeFixture: false,
    });
    const manifest = JSON.parse(readFileSync(join(builds.current.dir, 'ui-build-manifest.json')));
    const modules = ['hologram', 'detector', 'landscapes', 'scenery', 'acoustics'].map(name =>
      '/' + manifest.files.find(file => file.path.endsWith(`/${name}.mjs`)).path
    );
    const failPath = modules[1];
    const recordings = rendererBuild(builds.current).recordings;
    const external = new Set();
    const observe = request => {
      const url = new URL(request.url());
      if (/^https?:$/.test(url.protocol) && url.origin !== origin) external.add(url.origin);
    };
    t.context.on('request', observe);
    try {
      await t.goto('/app/home');
      await checkRenderedHome(t, 'fresh Home renders', { timeout: 30000, hard: true });
      await checkModules(t, 'First visit');
      await t.page.waitForFunction(async () => {
        const reg = await navigator.serviceWorker.getRegistration('/');
        return !!navigator.serviceWorker.controller && reg?.active?.state === 'activated' && !reg.installing;
      }, null, { timeout: 45000 });
      await t.app.leavePage(() => t.goto('/__upgrade/ready'));
      await t.app.control({ uiVersion: 'current', failPath });
      const [, outcome] = await Promise.all([
        t.context.waitForEvent('response', {
          predicate: res => res.url() === origin + failPath && res.status() === 503 && !!res.request().serviceWorker(),
          timeout: 45000,
        }),
        interruptedUpdate(t.page),
      ]);
      await t.equal('the interrupted worker cannot install', outcome, 'redundant');
      await t.app.leavePage(() => t.page.goto('about:blank'));
      await t.app.offline(async () => {
        await t.page.goto(origin + '/app/home', { waitUntil: 'commit', timeout: 20000 });
        await offlineSignIn(t.page, 20000);
        const cacheName = `aac-shell-${builds.older.shellBuildId}`;
        const state = await t.page.evaluate(async ({ cacheName, modules, recordings }) => ({
          runtime: document.querySelector('link[rel="modulepreload"]')?.getAttribute('href'),
          names: await caches.keys(),
          cached: await Promise.all(modules.map(async path => (await caches.match(path, { cacheName }))?.ok)),
          recordings: await Promise.all(recordings.map(async path => (await caches.match(path, { cacheName }))?.ok)),
        }), { cacheName, modules, recordings });
        await t.equal('offline launch runs the installed runtime', state.runtime, `/pkg/${builds.older.buildId}/aac_web.js`);
        await t.equal('only the installed shell survives', state.names.join(), cacheName);
        await t.check('all five modules remain in the installed cache', state.cached.every(Boolean), JSON.stringify(state.cached));
        await t.check('all seventeen recordings survive the interrupted update', state.recordings.length === 17 && state.recordings.every(Boolean), JSON.stringify(state.recordings));
        await checkModules(t, 'Offline restart');
      });
      await t.check('all runtime requests stay on the dashboard origin', external.size === 0, [...external].join(', '));
    } finally {
      t.context.off('request', observe);
      await t.app.control({ uiVersion: 'current', failPath: null });
    }
  },
};
