import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const page = readFileSync(new URL('../leptos/index.html', import.meta.url), 'utf8');
const begin = page.indexOf('const isStored = async path => {');
const end = page.indexOf('\n      };', page.indexOf('const keepScenes = async (modules, opened) => {')) + '\n      };'.length;
assert.ok(begin > 0 && end > begin, 'index.html defines isStored, then keepScenes');

const modules = ['/pkg/111111111111/hologram.mjs', '/pkg/222222222222/scenery.mjs'];
const recordings = ['/pkg/333333333333/score-heat.mp3', '/pkg/444444444444/touch.mp3'];
const all = [...modules, ...recordings];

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
  const make = new Function('navigator', 'localStorage', 'caches', 'document', 'fetch', page.slice(begin, end) + 'return keepScenes;');
  const keep = make(navigator, {
    getItem: (name) => memory.get(name) ?? null,
    setItem: (name, value) => memory.set(name, value),
    removeItem: (name) => memory.delete(name),
  }, { match: async (path) => (store.has(path) ? hand(200) : undefined) }, {
    querySelector: () => ({ content: JSON.stringify(recordings) }),
  }, fetch);
  return { keep: (opened) => keep(new Set(modules), opened), asked, answers, store, memory, registration, container, navigator };
}

test('a page start fetches nothing for a visitor who never opened the hologram', async () => {
  const visitor = device();
  await visitor.keep();
  assert.deepEqual(visitor.asked, []);
  assert.equal(visitor.memory.size, 0);
});

test('the first opening fetches what is missing, and later page starts only what changed', async () => {
  const visitor = device({ stored: [modules[0], recordings[1]] });
  await visitor.keep(true);
  assert.deepEqual(visitor.asked, [modules[1], recordings[0]]);
  await visitor.keep();
  assert.equal(visitor.asked.length, 2, 'everything is stored');
  visitor.store.delete(modules[0]);
  await visitor.keep();
  assert.deepEqual(visitor.asked.slice(2), [modules[0]]);
});

test('no file stays open after a look at it, because the browser frees a deleted file only when nobody holds it', async () => {
  const visitor = device({ stored: [modules[0], recordings[1]] });
  await visitor.keep(true);
  assert.equal(visitor.answers.length, 6, 'two found, two fetched and looked up again');
  assert.deepEqual(visitor.answers.map(({ bodyUsed }) => bodyUsed), Array(6).fill(true));
});

test('an opening before the worker is in charge waits for it, then stores everything', async () => {
  const visitor = device({ controlled: false });
  const kept = visitor.keep(true);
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
    await visitor.keep();
    assert.deepEqual(visitor.asked, all.slice(0, 2), label);
    assert.ok(visitor.memory.has('aac-keeps-scenes'), label);
  }
  const gone = device({ remembered: true, answer: (path) => (path === modules[1] ? 404 : 200) });
  await gone.keep();
  assert.deepEqual(gone.asked, modules);
  assert.ok(gone.memory.has('aac-keeps-scenes'));
  const offline = device({ remembered: true, answer: () => { throw new TypeError('offline'); } });
  await assert.rejects(offline.keep(), /offline/);
  assert.ok(offline.memory.has('aac-keeps-scenes'));
});

test('a full device is asked again only by the next opening', async () => {
  const visitor = device({ room: 1 });
  await visitor.keep(true);
  assert.deepEqual(visitor.asked, all.slice(0, 2));
  await visitor.keep();
  assert.equal(visitor.asked.length, 2, 'a page start does not download in vain');
  await visitor.keep(true);
  assert.equal(visitor.asked.length, 3);
});

test('a browser without a service worker, such as the iPhone app, keeps loading scenes from the server alone', async () => {
  const visitor = device();
  delete visitor.navigator.serviceWorker;
  await visitor.keep(true);
  assert.deepEqual(visitor.asked, []);
  assert.equal(visitor.memory.size, 0);
});
