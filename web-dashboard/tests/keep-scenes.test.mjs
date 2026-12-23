import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const page = readFileSync(new URL('../leptos/index.html', import.meta.url), 'utf8');
const between = (from, to) => {
  const begin = page.indexOf(from);
  const end = page.indexOf(to, begin);
  assert.ok(begin > 0 && end > begin, `index.html runs ${from}`);
  return page.slice(begin, end);
};

const names = ['hologram', 'detector', 'landscapes', 'scenery', 'acoustics'];
const modules = names.map((name, i) => `/pkg/${String(i + 1).repeat(12)}/${name}.mjs`);
const recordings = ['/pkg/666666666666/score-heat.mp3', '/pkg/777777777777/touch.mp3'];
const all = [...modules, ...recordings];
const controllers = names.reduce((source, name, i) => source.replace(`{{${name.toUpperCase()}}}`, modules[i]),
  between('const installControllers =', 'const cachedModules ='));
const start = between('const wasm = window.aacRuntimeDownload', '\n      } catch (error) {').replace('import(', 'load(');

function device({ stored = [], remembered = false, controlled = true, answer = () => 200, room = Infinity } = {}) {
  const store = new Set(stored);
  const memory = new Map(remembered ? [['aac-keeps-scenes', '1']] : []);
  const asked = [], answers = [];
  const hand = (status) => {
    answers.push(new Response('scene', { status }));
    return answers.at(-1);
  };
  const registration = { installing: null, waiting: null };
  const container = new EventTarget();
  container.controller = controlled ? {} : null;
  container.ready = Promise.resolve(registration);
  const navigator = { serviceWorker: container, connection: { saveData: false } };
  const fetch = async (path) => {
    asked.push(path);
    const status = await answer(path);
    if (status === 200 && store.size < room) store.add(path);
    return hand(status);
  };
  const startsPage = new Function(
    'window', 'navigator', 'localStorage', 'caches', 'document', 'fetch', 'location', 'WebAssembly', 'load', 'settle', 'setTimeout',
    `const startPage = 'home';\nlet glue = null;\n${controllers}\nreturn (async () => { ${start} })();`,
  );
  const loads = async () => {
    const window = { aacRuntimeDownload: Promise.resolve(new Response('runtime')) };
    const later = [];
    await startsPage(window, navigator, {
      getItem: (name) => memory.get(name) ?? null,
      setItem: (name, value) => memory.set(name, value),
      removeItem: (name) => memory.delete(name),
    }, { match: async (path) => (store.has(path) ? hand(200) : undefined) }, {
      querySelector: () => ({ content: JSON.stringify(recordings) }),
    }, fetch, { search: '' }, { compile: async () => ({}) }, async () => ({ default: async () => {} }), { resolve() {} }, (run) => later.push(run));
    assert.equal(later.length, 1, 'a start leaves one task for later');
    return { later: later[0], opened: () => window.aacKeepScenes(true) };
  };
  return {
    starts: async () => { await (await loads()).later(); },
    opensHologram: async () => {
      const { later, opened } = await loads();
      await later();
      await opened();
    },
    opensWhileItStarts: async () => {
      const { later, opened } = await loads();
      await Promise.all([later(), opened()]);
    },
    asked, answers, store, memory, registration, container, navigator,
  };
}

test('a page start fetches nothing for a visitor who never opened the hologram', async () => {
  const visitor = device();
  await visitor.starts();
  assert.deepEqual(visitor.asked, []);
  assert.equal(visitor.memory.size, 0);
});

test('the first opening fetches what is missing, and later page starts only what changed', async () => {
  const visitor = device({ stored: [modules[0], ...modules.slice(2), recordings[1]] });
  await visitor.opensHologram();
  assert.deepEqual(visitor.asked, [modules[1], recordings[0]]);
  await visitor.starts();
  assert.equal(visitor.asked.length, 2, 'everything is stored');
  visitor.store.delete(modules[0]);
  await visitor.starts();
  assert.deepEqual(visitor.asked.slice(2), [modules[0]]);
});

test('an opening while the page start is still fetching joins it, so no file is asked for twice', async () => {
  const reached = Promise.withResolvers(), online = Promise.withResolvers();
  const visitor = device({ remembered: true, stored: modules, answer: async () => { reached.resolve(); await online.promise; return 200; } });
  const both = visitor.opensWhileItStarts();
  await reached.promise;
  await new Promise(setImmediate);
  online.resolve();
  await both;
  assert.deepEqual(visitor.asked, recordings);
  visitor.store.delete(recordings[1]);
  await visitor.starts();
  assert.deepEqual(visitor.asked, [...recordings, recordings[1]], 'the next start looks again');
});

test('no file stays open after a look at it, because the browser frees a deleted file only when nobody holds it', async () => {
  const visitor = device({ stored: [modules[0], ...modules.slice(2), recordings[1]] });
  await visitor.opensHologram();
  assert.equal(visitor.answers.length, 5 + 2 * 2, 'five found, two fetched and looked up again');
  assert.deepEqual(visitor.answers.map(({ bodyUsed }) => bodyUsed), Array(9).fill(true));
});

test('an opening before the worker is in charge waits for it, then stores everything', async () => {
  const visitor = device({ controlled: false });
  const kept = visitor.opensHologram();
  await new Promise(setImmediate);
  assert.deepEqual(visitor.asked, []);
  visitor.container.controller = {};
  visitor.container.dispatchEvent(new Event('controllerchange'));
  await kept;
  assert.deepEqual(visitor.asked, all);
});

test('a data saver, an update and a missing file each stop the download and keep the wish for the next start', async () => {
  for (const [label, stop] of [
    ['data saver', (visitor) => { visitor.navigator.connection.saveData = true; }],
    ['update installing', (visitor) => { visitor.registration.installing = {}; }],
    ['update waiting', (visitor) => { visitor.registration.waiting = {}; }],
  ]) {
    const visitor = device({ remembered: true, answer: () => { if (visitor.asked.length === 2) stop(visitor); return 200; } });
    await visitor.starts();
    assert.deepEqual(visitor.asked, all.slice(0, 2), label);
    assert.ok(visitor.memory.has('aac-keeps-scenes'), label);
  }
  for (const [label, answer] of [
    ['a missing file', (path) => (path === modules[1] ? 404 : 200)],
    ['a lost connection', (path) => { if (path === modules[1]) throw new TypeError('offline'); return 200; }],
  ]) {
    const visitor = device({ remembered: true, answer });
    await visitor.starts();
    assert.deepEqual(visitor.asked, modules.slice(0, 2), label);
    assert.ok(visitor.memory.has('aac-keeps-scenes'), label);
    await visitor.starts();
    assert.equal(visitor.asked.length, 3, `${label}: the next start asks again`);
  }
});

test('a full device is asked again only by the next opening', async () => {
  const visitor = device({ room: 1 });
  await visitor.opensHologram();
  assert.deepEqual(visitor.asked, all.slice(0, 2));
  await visitor.starts();
  assert.equal(visitor.asked.length, 2, 'a page start does not download in vain');
  await visitor.opensHologram();
  assert.equal(visitor.asked.length, 3);
});

test('a browser without a service worker, such as the iPhone app, keeps loading scenes from the server alone', async () => {
  const visitor = device();
  delete visitor.navigator.serviceWorker;
  await visitor.opensHologram();
  assert.deepEqual(visitor.asked, []);
  assert.equal(visitor.memory.size, 0);
});
